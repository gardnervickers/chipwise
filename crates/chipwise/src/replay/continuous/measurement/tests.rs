use super::super::{
    Arc, AtomicBool, Cursor, Frame, Incoming, MotionProgram, MotionSource, StockShape, Tool, seed,
};
use crate::replay::{Presence, StockLimits, StockReason, StockReport, StockRequest};
use chipwise_cutter::CutterShape;
use chipwise_kinematics::Xyz;
use chipwise_sim::motion::{JointMove, MoveKind, Timing};
use std::time::Instant;

fn cut(index: usize, y: f64, z: f64) -> JointMove {
    let x = (index % 2) as f64;
    let from = [x, y, z, 0., 0., 0.];
    let to = [1. - x, y, z, 0., 0., 0.];
    let mut m = JointMove::new(MoveKind::Linear, from, to, index as f64, index as f64 + 1.);
    m.tool = Some(0);
    m
}

// Synthetic command fixture. This exercises the bound cursor below the
// real public source validation, which has independent integration tests.
fn source(moves: Vec<JointMove>) -> MotionSource {
    let frame = Frame {
        origin: [0.; 3],
        rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    let shape = StockShape::Box {
        min: [-1.; 3],
        max: [1.; 3],
    };
    let blank = seed::shape(shape).unwrap();
    let tools =
        vec![Tool::from_shape(1, CutterShape::Flat { diameter: 1. }, 2., 3., 1., &[]).unwrap()];
    let motion = Arc::new(MotionProgram {
        total: moves.len() as f64,
        moves,
        tools: vec![1],
        findings: vec![],
        timing: Timing::Feed,
        max_tip_feed_ratio: 0.,
        winding_turns_by_axis: Default::default(),
    });
    MotionSource {
        setup: "top".into(),
        motion,
        machine: Box::new(Xyz::default()),
        tools,
        ops: vec![],
        frame,
        posted: None,
        program: None,
        unavailable_id: uuid::Uuid::new_v4(),
        plan_key: None,
        audit_key: None,
        key: Some([1; 32]),
        incoming: Incoming::Blank(blank),
        complete: true,
        depth: 0,
    }
}

fn query<'a>(
    source: &MotionSource,
    cursor: Cursor,
    request: StockRequest<'a>,
    single: bool,
    limits: StockLimits,
) -> StockReport<'a> {
    let at = source.bind(cursor).unwrap();
    let canceled = AtomicBool::new(false);
    let start = Instant::now();
    let report = if single {
        at.inspect_stock_at(request, 1, limits, &canceled).unwrap()
    } else {
        at.inspection(1, limits, &canceled)
            .unwrap()
            .inspect(request)
            .unwrap()
    };
    assert!(report.matches(&at, request, 1, limits));
    eprintln!(
        "WINDOW moves={} single={single} limit={} elapsed_ms={:.3} any={:?} reason={:?} {:?}",
        at.move_count(),
        limits.bytes,
        start.elapsed().as_secs_f64() * 1e3,
        report.result.any,
        report.result.reason,
        report.stats
    );
    report
}

#[test]
fn point_fits_while_full_index_exceeds_default_memory() {
    // A run of 110,000 constant-axis moves now fits a complete
    // prefix. Keep the same challenge above the default budget.
    let src = source((0..160_000).map(|i| cut(i, 0., 100.)).collect());
    let ask = StockRequest::point([0.; 3]);
    let limits = StockLimits::default();
    let reference = query(
        &src,
        Cursor::End,
        ask,
        false,
        StockLimits {
            bytes: 64 << 20,
            ..limits
        },
    );
    assert_eq!(reference.result.any, Presence::Material);
    assert!(reference.stats.peak_bytes > limits.bytes);
    let failed = query(&src, Cursor::End, ask, false, limits);
    assert_eq!(failed.result.reason, Some(StockReason::Memory));
    assert_eq!(failed.stats.bytes, 0);
    let answer = query(&src, Cursor::End, ask, true, limits);
    assert_eq!(answer.result, reference.result);
    assert!(answer.stats.peak_bytes < 1 << 20);
}

fn same<'a>(src: &MotionSource, cursor: Cursor, ask: StockRequest<'a>) -> StockReport<'a> {
    let limits = StockLimits::default();
    let full = query(src, cursor, ask, false, limits);
    let scoped = query(src, cursor, ask, true, limits);
    assert_eq!(scoped.result, full.result);
    scoped
}

#[test]
fn clock_edges_and_noncutting_components_survive_filtering() {
    let src = source(vec![cut(0, 0., 0.)]);
    let ask = StockRequest::point([0.8, 0., 0.25]);
    for (cursor, expected) in [
        (Cursor::Before(0), Presence::Material),
        (Cursor::Through(0, 0.), Presence::Material),
        (Cursor::Through(0, 0.2), Presence::Material),
        (Cursor::Through(0, 0.4), Presence::Clear),
        (Cursor::End, Presence::Clear),
    ] {
        let r = same(&src, cursor, ask);
        assert_eq!(r.result.any, expected);
        let edited = source(vec![cut(0, 0.8, 0.)]);
        assert!(!r.matches(
            &edited.bind(cursor).unwrap(),
            ask,
            1,
            StockLimits::default()
        ));
        assert_eq!(same(&edited, cursor, ask).result.any, Presence::Material);
    }
    for (y, expected) in [
        (0.499999, Presence::Clear),
        (0.5, Presence::Unknown),
        (0.500001, Presence::Material),
    ] {
        let r = same(&src, Cursor::End, StockRequest::point([0.25, y, 0.5]));
        assert_eq!(r.result.any, expected);
    }
    let start = StockRequest::point([0., 0., 0.25]);
    assert_eq!(
        same(&src, Cursor::Through(0, 0.), start).result.any,
        Presence::Clear
    );
    let mut rapid = cut(0, 0., 0.);
    rapid.kind = MoveKind::Rapid;
    let mut holder = source(vec![cut(0, 0., -3.5)]);
    holder.tools[0] = Tool::from_shape(
        1,
        CutterShape::Flat { diameter: 1. },
        2.,
        3.,
        1.,
        &[(2., 2.)],
    )
    .unwrap();
    for (at, point) in [
        (source(vec![rapid]), start),
        (source(vec![cut(0, 0., -2.5)]), start),
        (holder, StockRequest::point([0.5, 0.85, 0.25])),
    ] {
        let m = same(&at, Cursor::End, point);
        assert_eq!(m.result.reason, Some(StockReason::Contact));
        assert!(!m.result.achieved);
    }
}

#[test]
fn peak_uses_the_entire_seed_in_the_rotated_later_setup() {
    use crate::replay::{Floor, StockMetric};
    // Old coordinates are [2-y,-z,x-4] after both remounts. The work
    // plane below cancels this map. Requested Z lies far below the cut.
    let turn = [
        0., -1., 0., 3., 0., 0., -1., 0., 1., 0., 0., -4., 0., 0., 0., 1.,
    ];
    let shift = [
        1., 0., 0., 0., 0., 1., 0., 1., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    for z in [0.25, 0.45] {
        let mut first = source(vec![]);
        first.incoming = Incoming::Transfer(
            Arc::new(source(
                (0..171)
                    .map(|i| cut(i, 0., if i == 33 { z } else { 100. }))
                    .collect(),
            )),
            turn,
        );
        let mut second = source(vec![]);
        second.incoming = Incoming::Transfer(Arc::new(first), shift);
        let mut ask = StockRequest::region([0.2, 0.1, -100.], [0.4, 0.2, -100.]);
        ask.domain.origin = [4., 2., 0.];
        ask.domain.axes = [[0., -1., 0.], [0., 0., -1.], [1., 0., 0.]];
        ask.metric = StockMetric::Peak {
            floor: Floor::Quadratic {
                constant: 0.25,
                linear: [0.; 2],
                square: [0.; 3],
                trim: &[],
            },
            allowance_mm: 0.,
            error_mm: 0.,
            limit_mm: 0.01,
        };
        let mut index = crate::replay::StockInspector::default();
        let at = second.bind(Cursor::End).unwrap();
        let stop = AtomicBool::new(false);
        let limits = StockLimits::default();
        index
            .inspect(&at, StockRequest::point([9.; 3]), 1, limits, &stop)
            .unwrap();
        let m = same(&second, Cursor::End, ask).result;
        assert_eq!(index.inspect(&at, ask, 2, limits, &stop).unwrap().result, m);
        assert!(index.skipped_moves() > 100);
        assert!(m.achieved);
        assert_eq!(m.interval.unwrap().high <= 0.01, z == 0.25);
        let buried = StockRequest::point([4.35, 1.72, -0.15]);
        let expected = if z == 0.25 {
            Presence::Clear
        } else {
            Presence::Material
        };
        assert_eq!(same(&second, Cursor::End, buried).result.any, expected);
        assert_eq!(
            index
                .inspect(&at, buried, 3, limits, &stop)
                .unwrap()
                .result
                .any,
            expected
        );
    }
}

#[test]
fn no_truncation_or_fallback_for_remote_failures() {
    use crate::replay::StockStop;
    let mut bad = cut(0, 0., 100.);
    bad.to[0] = f64::NAN;
    let mut missing = source(vec![]);
    missing.incoming = Incoming::Missing(StockReason::History);
    let mut unresolved = source(vec![]);
    unresolved.key = None;
    let mut partial = source(vec![]);
    partial.complete = false;
    let ask = StockRequest::point([0.; 3]);
    for (s, reason) in [
        (source(vec![bad]), StockReason::Unsupported),
        (missing, StockReason::History),
        (unresolved, StockReason::History),
        (partial, StockReason::History),
    ] {
        let m = same(&s, Cursor::End, ask);
        assert_eq!(m.result.reason, Some(reason));
        assert_eq!(m.stats.bytes, 0);
    }
    let src = source((0..500).map(|i| cut(i, 0., 100.)).collect());
    let at = src.bind(Cursor::End).unwrap();
    let limits = StockLimits::default();
    let m = query(
        &src,
        Cursor::End,
        ask,
        true,
        StockLimits {
            work: 100,
            ..limits
        },
    );
    assert_eq!(m.result.reason, Some(StockReason::Work));
    assert_eq!(m.stats.bytes, 0);
    let stop = std::cell::Cell::new(0usize);
    let canceled = || {
        stop.set(stop.get() + 1);
        stop.get() >= 100
    };
    let mut b = chipwise_dexel::stock::proof::Budget::new(limits.work, limits.bytes, &canceled);
    assert!(matches!(at.window(ask, &mut b), Err(StockStop::Canceled)));
    assert!(b.stats().work > 40);
    assert_eq!(same(&src, Cursor::End, ask).result.any, Presence::Material);
    let nearby = source((0..500).map(|i| cut(i, 0., -0.25)).collect());
    let m = query(
        &nearby,
        Cursor::End,
        ask,
        true,
        StockLimits {
            bytes: 4096,
            ..limits
        },
    );
    assert_eq!(m.result.reason, Some(StockReason::Memory));
    assert_eq!(m.stats.bytes, 0);
    assert_eq!(same(&nearby, Cursor::End, ask).result.any, Presence::Clear);
}

#[test]
fn range_reuse_requires_a_complete_source_and_cursor() {
    use crate::replay::StockInspector;
    let stop = AtomicBool::new(false);
    let limits = StockLimits::default();
    let mut index = StockInspector::default();
    let target = StockRequest::point([0.8, 0., 0.25]);
    let far = StockRequest::point([0.3, 0.7, 0.25]);
    let run = |z| {
        source(
            (0..257)
                .map(|i| cut(i, 0., if i == 256 { z } else { 100. + i as f64 }))
                .collect(),
        )
    };
    let original = run(0.);
    let edit = run(0.45);
    let mut step = 0;
    for (src, cursor, expected) in [
        (&original, Cursor::End, Presence::Clear),
        (&edit, Cursor::End, Presence::Material),
        (&original, Cursor::End, Presence::Clear),
        (&original, Cursor::Before(256), Presence::Material),
        (&original, Cursor::Through(256, 0.), Presence::Material),
        (&original, Cursor::Through(256, 0.2), Presence::Material),
        (&original, Cursor::Through(256, 0.4), Presence::Clear),
    ] {
        let at = src.bind(cursor).unwrap();
        let fresh = at.inspect_stock_at(target, 0, limits, &stop).unwrap();
        assert_eq!(fresh.result.any, expected);
        index.inspect(&at, far, step, limits, &stop).unwrap();
        assert_eq!(index.skipped_moves(), 0);
        assert!(index.retained_bytes() > 0);
        step += 1;
        let warm = index.inspect(&at, target, step, limits, &stop).unwrap();
        assert_eq!(warm.result, fresh.result);
        // The raised floor and short partial commands also miss this
        // point. The last command is relevant only when it clears it.
        let skips = if expected == Presence::Clear || matches!(cursor, Cursor::Before(_)) {
            256
        } else {
            257
        };
        assert_eq!(index.skipped_moves(), skips);
        assert!(warm.matches(&at, target, step, limits));
        assert!(!warm.matches(&at, target, step - 1, limits));
        assert!(warm.stats.peak_bytes >= index.retained_bytes());
        let broad = StockRequest::region([-1.; 3], [1., 1., 500.]);
        assert_eq!(
            index
                .inspect(&at, broad, step, limits, &stop)
                .unwrap()
                .result,
            at.inspect_stock_at(broad, step, limits, &stop)
                .unwrap()
                .result
        );
        assert_eq!(index.skipped_moves(), 0);
        step += 1;
    }
    let at = original.bind(Cursor::End).unwrap();
    for limits in [limits, StockLimits { bytes: 1, ..limits }] {
        let r = index.inspect(&at, target, step, limits, &stop).unwrap();
        assert!(r.stats.peak_bytes <= limits.bytes);
    }
    assert_eq!(index.retained_bytes(), 0);
}

#[test]
fn range_interruption_and_invalid_distant_motion_do_not_publish() {
    use crate::replay::{StockInspector, StockStop};
    let stop = AtomicBool::new(false);
    let limits = StockLimits::default();
    let mut index = StockInspector::default();
    let target = StockRequest::point([0.5, 0., 0.25]);
    let mut moves = (0..4096).map(|i| cut(i, 0., 100.)).collect::<Vec<_>>();
    let first = source(moves.clone());
    let at = first.bind(Cursor::End).unwrap();
    let checks = std::cell::Cell::new(0);
    let interrupted = || {
        checks.set(checks.get() + 1);
        checks.get() >= 1024
    };
    assert!(matches!(
        index.inspect_until(&at, target, 2, limits, &interrupted),
        Err(StockStop::Canceled)
    ));
    assert_eq!(index.retained_bytes(), 0);
    let failed = index
        .inspect(
            &at,
            target,
            2,
            StockLimits {
                work: 2048,
                ..limits
            },
            &stop,
        )
        .unwrap();
    assert_eq!(failed.result.reason, Some(StockReason::Work));
    assert_eq!(index.retained_bytes(), 0);
    let fresh = at.inspect_stock_at(target, 3, limits, &stop).unwrap();
    assert_eq!(
        index.inspect(&at, target, 3, limits, &stop).unwrap().result,
        fresh.result
    );
    assert_eq!(index.skipped_moves(), 0);
    checks.set(0);
    assert!(matches!(
        index.inspect_until(&at, target, 4, limits, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 32
        }),
        Err(StockStop::Canceled)
    ));
    assert_eq!(
        index.inspect(&at, target, 5, limits, &stop).unwrap().result,
        fresh.result
    );
    assert_eq!(index.skipped_moves(), 4096);
    moves[4095].to[0] = f64::NAN;
    let missing = source(moves);
    let result = index
        .inspect(
            &missing.bind(Cursor::End).unwrap(),
            target,
            6,
            limits,
            &stop,
        )
        .unwrap();
    assert_eq!(result.result.reason, Some(StockReason::Unsupported));
    assert_eq!(index.retained_bytes(), 0);
}
