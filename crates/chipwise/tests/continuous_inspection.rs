//! Public consumer and geometry checks. All coordinates are commanded
//! millimetres in the setup frame. No section or display votes participate.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    replay::{
        DecodedCursor, Floor, PlannedCursor, Playback, PlaybackInput, Presence, StockLimits,
        StockMetric, StockReason, StockRequest, StockStop,
    },
};
use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    stock::{
        StockShape,
        inspect::{Window, measure},
        proof::Budget,
        seed,
    },
    tool::Tool,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_sim::motion::{JointMove, MoveKind};
use chipwise_verify::continuous::{append_motion, append_window};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

/// A single decoded roller move, program line 2594. The generic table
/// pivot is at Z20, so translate both fixture and tool commands by 20.
/// The two nearest X/Y rays are cut on this move. The actual +0.5 mm
/// point on face 14746 at v=0.625, and its Z ray, remain in stock.
#[test]
fn a_two_to_one_air_vote_misses_the_roller() {
    let table = profiles::named("xyza-table").unwrap();
    let kin = table.kinematics(&Setup::default()).unwrap();
    let mut cut = JointMove::new(
        MoveKind::Linear,
        [-45.428, 0.0002, 38.3904, -3982.7778, 0., 0.],
        [-45.4276, 0.0001, 38.3551, -3983.0556, 0., 0.],
        0.,
        1.,
    );
    cut.tool = Some(0);
    let tool = Tool::from_shape(
        9,
        CutterShape::Ball { diameter: 6. },
        18.,
        19.,
        6.,
        &[(20., 35.)],
    )
    .unwrap();
    let stock = seed::shape(StockShape::Cylinder {
        start: [-112., 0., 20.],
        end: [0., 0., 20.],
        radius: 19.,
    })
    .unwrap();
    let mut budget = Budget::new(1 << 20, 1 << 20, &|| false);
    let after = append_motion(
        stock.clone(),
        kin.as_ref(),
        &[cut],
        std::slice::from_ref(&tool),
        1.,
        0.002,
        &mut budget,
    )
    .unwrap();
    let [x, y, z] = [-45.44110285302922, -7.138896254053816, 16.850117652820423];
    let [cx, cy, cz] = [-45.28125, -6.988505747126435, 17.03448275862069];
    for ([px, py, pz], expected) in [
        ([x, y, z], Presence::Material),
        ([x, cy, cz], Presence::Clear),
        ([cx, y, cz], Presence::Clear),
        ([cx, cy, z], Presence::Material),
    ] {
        // Independent inverse of the A rotation. Every tested point stays
        // below the equator. The centre travels <0.15 mm per unit fraction
        // (XYZ translation + 22 mm lever times angular travel). Each point
        // on the sweep lies within 0.15/128 of one sampled centre.
        let mut gap = f64::INFINITY;
        for i in 0..=64 {
            let f = i as f64 / 64.;
            let [tx, ty, tz, a, _, _] =
                std::array::from_fn(|i| cut.from[i] + f * (cut.to[i] - cut.from[i]));
            let (s, c) = a.to_radians().sin_cos();
            let radial = (px - tx).hypot(py * c - pz * s - ty);
            let axial = py * s + pz * c - (tz - 20.);
            assert!(axial < 3.);
            gap = gap.min(radial.hypot(axial - 3.) - 3.);
        }
        match expected {
            Presence::Material => assert!(gap - 0.15 / 128. > 0.05),
            Presence::Clear => assert!(gap < -0.04),
            _ => unreachable!(),
        }
        let request = StockRequest::point([px, py, pz + 20.]);
        let result = measure(Ok(&after), request, &mut budget).unwrap();
        assert_eq!(result.any, expected, "{gap} {result:?}");
        // The fixed window must include the curved intermediate motion,
        // including when both ends miss the requested point.
        let window = Window::new(stock.clone(), request, &[], &mut budget).unwrap();
        let local = append_window(
            window,
            kin.as_ref(),
            &[cut],
            std::slice::from_ref(&tool),
            1.,
            0.002,
            &mut budget,
        )
        .unwrap()
        .finish(&mut budget)
        .unwrap();
        assert_eq!(local, result);
    }
}

#[test]
fn publication_binds_clock_cut_request_budget_and_generation() {
    let job: Job = serde_json::from_value(json!({
        "machine":"pm728vt", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing",
            "enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
    }))
    .unwrap();
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let cancel = AtomicBool::new(false);
    let planned = Playback::build(PlaybackInput {
        setup: "top",
        part: document.part().inner(),
        planned: plan.planned(),
        previous: None,
        memo: None,
        canceled: &cancel,
        timing: &|_, _| {},
    })
    .unwrap();
    let play = planned.stock_at(PlannedCursor::End).unwrap();
    let setup = &verification.setups()[0];
    let current = setup.stock_at(DecodedCursor::End).unwrap();
    let before = setup.stock_at(DecodedCursor::Before(0)).unwrap();
    let limits = StockLimits::default();
    // The rectangle-only API distinguishes original air. It must agree
    // with the quantitative result at the identical planned cursor.
    for x in [1., 10000.] {
        let min = [x, 1., 1.];
        let max = [x + 0.1, 1.1, 1.];
        let region = planned
            .inspect_region(min, max, planned.motion.moves.len() as f64, &cancel)
            .unwrap();
        let measured = play
            .inspect_stock_at(StockRequest::region(min, max), 6, limits, &cancel)
            .unwrap();
        match region {
            chipwise::replay::StockRegion::InteriorPoint(p) => {
                assert_eq!(measured.result.any, Presence::Material);
                assert_eq!(measured.result.solid.unwrap().local, p);
            }
            chipwise::replay::StockRegion::OutsideBlank => {
                assert_eq!(measured.result.any, Presence::Clear)
            }
            other => panic!("expected solid or original air at {x}: {other:?}"),
        }
    }
    let point = StockRequest::point([1., 1., 1.]);
    let mut session = current.inspection(8, limits, &cancel).unwrap();
    let report = session.inspect(point).unwrap();
    assert_eq!(report.result.any, Presence::Material, "{report:?}");
    assert!(report.matches(&current, point, 8, limits));
    assert!(!report.matches(&play, point, 8, limits));
    assert!(!report.matches(&before, point, 8, limits));
    assert!(!report.matches(&current, point, 9, limits));
    let empty = StockLimits { work: 0, ..limits };
    assert!(!report.matches(&current, point, 8, empty));
    let denied = current.inspect_stock_at(point, 9, empty, &cancel).unwrap();
    assert_eq!(denied.result.reason, Some(StockReason::Work));
    let no_memory = StockLimits { bytes: 0, ..limits };
    let stopped = current
        .inspect_stock_at(point, 9, no_memory, &cancel)
        .unwrap();
    assert_eq!(stopped.result.reason, Some(StockReason::Memory));
    assert!(stopped.result.solid.is_none() && stopped.stats.peak_bytes == 0);
    let pressure = StockLimits {
        bytes: report.stats.bytes - 1,
        ..limits
    };
    let failed = current
        .inspection(10, pressure, &cancel)
        .unwrap()
        .inspect(point)
        .unwrap();
    assert_eq!(failed.result.reason, Some(StockReason::Memory));
    assert_eq!(failed.stats.bytes, 0);
    assert!(failed.stats.peak_bytes > 0 && failed.stats.peak_bytes <= pressure.bytes);
    let single = current
        .inspect_stock_at(point, 10, pressure, &cancel)
        .unwrap();
    assert_eq!(single.result, report.result);
    assert!(single.stats.peak_bytes <= pressure.bytes);
    // The budget belongs to the pinned batch. Repeating a question does
    // not grant fresh work or return the previous result on exhaustion.
    let one = StockLimits {
        work: report.stats.work,
        ..limits
    };
    let mut batch = current.inspection(11, one, &cancel).unwrap();
    assert_eq!(batch.inspect(point).unwrap().result, report.result);
    let exhausted = batch.inspect(point).unwrap();
    assert_eq!(exhausted.result.reason, Some(StockReason::Work));
    assert!(exhausted.result.solid.is_none() && exhausted.stats.work == one.work);
    let patch = |allowance_mm| StockRequest {
        metric: StockMetric::Peak {
            floor: Floor::Quadratic {
                constant: 0.,
                linear: [0.; 2],
                square: [0.; 3],
                trim: &[],
            },
            allowance_mm,
            error_mm: 0.,
            limit_mm: 0.01,
        },
        ..StockRequest::region([1., 1., 0.], [2., 2., 0.])
    };
    let excess = session.inspect(patch(1.)).unwrap();
    assert!(excess.result.interval.unwrap().low > 0.01);
    assert!(!excess.matches(&current, patch(1.001), 8, limits));
    let trim = [[[1., 1., 0.], [2., 1., 0.], [1., 2., 0.]]];
    let mut selection = patch(1.);
    let StockMetric::Peak { ref mut floor, .. } = selection.metric else {
        unreachable!()
    };
    *floor = Floor::Triangles(&trim);
    let measured = session.inspect(selection).unwrap();
    assert!(measured.result.interval.unwrap().low > 0.01);
    assert!(measured.matches(&current, selection, 8, limits));
    let mut edited = trim;
    edited[0][1][2] = 0.001;
    let StockMetric::Peak { ref mut floor, .. } = selection.metric else {
        unreachable!()
    };
    *floor = Floor::Triangles(&edited);
    assert!(!measured.matches(&current, selection, 8, limits));
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(session.inspect(point), Err(StockStop::Canceled));
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(
        report.result,
        current
            .inspect_stock_at(point, 10, limits, &cancel)
            .unwrap()
            .result
    );
}
