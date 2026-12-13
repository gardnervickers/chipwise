//! End-to-end baseline for a client that edits a rough-to-finish CAM job.
//!
//! Rough and finish the same pocket through the public library. Run the
//! original allowance, an edit and its undo on one engine, and compare each
//! with a fresh engine. Repeat with the part turned 90 degrees in its setup.
//!
//! From the repository root, in the project development shell:
//!
//! ```sh
//! cargo run --locked --profile quick -p chipwise --example rough_finish_acceptance
//! ```
//!
//! The example uses a bundled STEP coupon and a virtual XYZ machine. It checks
//! sampled planning and replay stock, including points near the pocket rim
//! and rounded corners, and requires both operations in the released program.
//! It writes no NC files and performs no physical cuts.
//!
//! Each timing column reports cumulative elapsed milliseconds from the plan
//! request. The first useful preview contains cutting motion with no reported
//! contact. The remaining columns mark completion of planning, posted replay,
//! and release. Timings depend on the host and load and are measurements only.

use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, Plan, PlanControl, PostRequest, Posted,
    SimControl, Verification,
    job::{OperationTargets, Origin, OriginZ, Setup, SetupAxis, Stock, Workholding},
    post::program_identity,
};
use serde_json::json;

#[path = "rough_finish_acceptance/evidence.rs"]
mod evidence;

const COUPON: &[u8] = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step");
const FLOOR_FACE: usize = 14;
const SETUP: &str = "top";
const ORIGINAL_ALLOWANCE_MM: f64 = 0.15;
const EDITED_ALLOWANCE_MM: f64 = 0.45;
const ALLOWANCE: &str = "bottom_allowance_mm";

#[derive(Clone, Copy)]
enum Mount {
    Aligned,
    Turned,
}

impl Mount {
    fn name(self) -> &'static str {
        match self {
            Self::Aligned => "aligned",
            Self::Turned => "turned 90 degrees",
        }
    }

    fn model_x(self) -> [f64; 3] {
        match self {
            Self::Aligned => [1., 0., 0.],
            Self::Turned => [0., 1., 0.],
        }
    }

    fn work_point(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Aligned => [x, y, z],
            Self::Turned => [y, -x, z],
        }
    }
}

struct Operations {
    rough: String,
    finish: String,
}

fn author(part: &Part, mount: Mount) -> Result<(Document, Operations), Error> {
    let mut setup = Setup {
        suggest: false,
        three_axis: true,
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Origin::default()
        },
        ..Setup::default()
    };
    setup.axes.x = SetupAxis::along(mount.model_x());
    let mut job = Job {
        machine: "xyz".into(),
        setups: vec![setup],
        stock: Stock::grown([0.; 3], [0.; 3]),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    job.step.filename = "small-pocket.step".into();
    job.prefs.keep_operation_order = true;
    let floor = part
        .face_reference(FLOOR_FACE)
        .ok_or_else(|| Error::InvalidJob("The pocket floor face is missing".into()))?;
    let targets = OperationTargets {
        face_references: vec![floor],
        ..OperationTargets::default()
    };
    let rough = job
        .add_operation(
            "roughing",
            SETUP,
            targets.clone(),
            None,
            [
                ("tool".into(), json!("em4")),
                ("radial_allowance_mm".into(), json!(0.)),
                (ALLOWANCE.into(), json!(ORIGINAL_ALLOWANCE_MM)),
            ]
            .into_iter()
            .collect(),
        )
        .map_err(Error::InvalidJob)?;
    let finish = job
        .add_operation(
            "flat_finish",
            SETUP,
            targets,
            Some(&rough),
            [
                ("tool".into(), json!("em4")),
                ("radial_allowance_mm".into(), json!(0.)),
                (ALLOWANCE.into(), json!(0.)),
                ("stepdown_mm".into(), json!(0.6)),
                ("pattern".into(), json!("parallel")),
                ("boundary_cleanup".into(), json!(true)),
            ]
            .into_iter()
            .collect(),
        )
        .map_err(Error::InvalidJob)?;
    Ok((
        Document::new(part.clone(), job),
        Operations { rough, finish },
    ))
}

fn set_allowance(document: &mut Document, operations: &Operations, millimeters: f64) {
    document.edit(|job| {
        let rough = job
            .operations
            .iter_mut()
            .find(|op| op.id == operations.rough)
            .expect("the authored roughing operation");
        rough.overrides.insert(ALLOWANCE.into(), json!(millimeters));
    });
}

struct Timing {
    first_preview: Duration,
    planned: Duration,
    verified: Duration,
    verified_program: Duration,
}

struct Outcome {
    plan: Plan,
    verification: Verification,
    posted: Posted,
    timing: Timing,
}

fn run(engine: &Engine, document: &Document, previous: &[&Outcome]) -> Result<Outcome, Error> {
    let mut control = PlanControl::default();
    control.record_stock = true;
    let first_preview = Arc::new(OnceLock::new());
    let notify = Arc::clone(&first_preview);
    let started = Instant::now();
    control.preview = Some(Arc::new(move |event| {
        if event.path.is_some_and(|path| path.cutting_length() > 0.) && event.contacts.is_empty() {
            let _ = notify.set(started.elapsed());
        }
    }));
    let plan = engine.plan(document, &control)?;
    let planned = started.elapsed();
    let request = PostRequest::default();
    let verification = engine.verify(document, &plan, &SimControl::default())?;
    let verified = started.elapsed();
    let posted = engine.evaluate_post(document, &plan, &verification, &request)?;
    let verified_program = started.elapsed();
    for previous in previous {
        assert!(matches!(
            engine.evaluate_post(document, &plan, &previous.verification, &request),
            Err(Error::Stale)
        ));
    }
    assert!(
        plan.planning_findings().next().is_none(),
        "planning findings {:?}",
        plan.planning_findings()
            .map(|f| f.text())
            .collect::<Vec<_>>()
    );
    let [decision] = posted.decisions.as_slice() else {
        panic!("expected a single setup decision");
    };
    let [program] = posted.files.as_slice() else {
        panic!("expected a released program, got {decision:#?}");
    };
    assert!(decision.eligible && posted.held.is_empty(), "{decision:#?}");
    assert_eq!(
        decision.replayed_identity.as_deref(),
        Some(program_identity(&program.text).as_str())
    );
    Ok(Outcome {
        plan,
        verification,
        posted,
        timing: Timing {
            first_preview: *first_preview.get().expect("no cutting preview arrived"),
            planned,
            verified,
            verified_program,
        },
    })
}

fn revision(
    engine: &Engine,
    document: &Document,
    operations: &Operations,
    mount: Mount,
    label: &str,
    retains_witness: bool,
    previous: &[&Outcome],
) -> Result<Outcome, Error> {
    let warm = run(engine, document, previous)?;
    let fresh = run(&Engine::new(EngineOptions::default()), document, &[])?;
    for (history, outcome) in [("session", &warm), ("fresh", &fresh)] {
        let t = &outcome.timing;
        let ms = |duration: Duration| duration.as_secs_f64() * 1000.;
        println!(
            "{} | {label} | {history} | {:.1} | {:.1} | {:.1} | {:.1}",
            mount.name(),
            ms(t.first_preview),
            ms(t.planned),
            ms(t.verified),
            ms(t.verified_program),
        );
        evidence::check(outcome, operations, mount, retains_witness)?;
    }
    evidence::compare(&warm, &fresh, operations, mount)?;
    Ok(warm)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let part = Part::from_step(COUPON)?;
    println!(
        "Setup | Revision | Engine | First cutting preview (ms) | Planned (ms) | Verified (ms) | Released (ms)"
    );
    for mount in [Mount::Aligned, Mount::Turned] {
        let engine = Engine::new(EngineOptions::default());
        let (mut document, operations) = author(&part, mount)?;
        let original = revision(
            &engine,
            &document,
            &operations,
            mount,
            "original",
            false,
            &[],
        )?;
        set_allowance(&mut document, &operations, EDITED_ALLOWANCE_MM);
        let edited = revision(
            &engine,
            &document,
            &operations,
            mount,
            "edited",
            true,
            &[&original],
        )?;
        set_allowance(&mut document, &operations, ORIGINAL_ALLOWANCE_MM);
        let undone = revision(
            &engine,
            &document,
            &operations,
            mount,
            "undone",
            false,
            &[&edited, &original],
        )?;
        evidence::compare(&original, &undone, &operations, mount)?;
    }
    Ok(())
}
