//! Floor turn placement between adjacent through-wall strokes.
use super::*;
use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
use chipwise_cutter::Cutter;
use chipwise_geom::{Aabb3, Rigid, tolerance::ToleranceBudget};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::OpId;

const R: f64 = 3.;
const EXT: f64 = 1.;
const FEED: f64 = 510.;
// Chart X extent of the blank, deliberately off center.
const SPAN: [f64; 2] = [-40., 25.];

struct Case {
    origin: Point3,
    outer: f64,
    profile: &'static [(f64, f64)],
    mode: Mode,
    width: f64,
}

fn upright() -> Case {
    let origin = Point3::new(130., -45., 18.);
    Case {
        origin,
        outer: 9.4,
        profile: &[(0., 5.), (4., 5.)],
        mode: Mode::Levels,
        width: 1.2,
    }
}
fn drafted() -> Case {
    let (origin, mode) = (Point3::new(-60., 75., -12.), Mode::SingleTilt);
    Case {
        origin,
        outer: 12.,
        profile: &[(0., 8.6), (6., 7.4)],
        mode,
        width: 1.2,
    }
}
// Every lateral step exceeds the radius.
fn wide() -> Case {
    Case {
        outer: 14.3,
        width: 5.,
        ..upright()
    }
}

fn run(case: &Case, turns: FloorTurns) -> Result<Vec<PoseSample>, PlanError> {
    let o = case.origin;
    let chart = PlaneChart::new(Rigid::from_axes(o, Unit3::X, Unit3::Y, 0.).unwrap());
    let top = case.profile.last().unwrap().0;
    let min = o + Point3::new(SPAN[0], -10., top - 8.);
    let max = o + Point3::new(SPAN[1], case.outer, top);
    let stock = AnalyticStock::new(StockBlank::Box(Aabb3 { min, max }), 0.01).unwrap();
    let tool = Cutter::new(CutterShape::Flat { diameter: 2. * R }, 12.).unwrap();
    let ctx = PatternCtx {
        op: &OpId("turns".into()),
        chart: &chart,
        region: None,
        cutter: &tool,
        tolerance: &ToleranceBudget::new(0.1, [0.01; 5]).unwrap(),
        stock: Some(&stock),
        depth: 0.,
        cancellation: &CancellationToken::default(),
    };
    let pattern = ThroughWall {
        floor_turns: turns,
        section: Section::Extruded(case.profile, case.mode),
        limits: Limits {
            leave_min: 0.225,
            leave_max: 0.31,
            width: case.width,
        },
        stepdown: top,
        tilt_clearance: 0.,
        feed: FEED,
        link_feed: 340.,
        extension: EXT,
    };
    let samples = |passes: Vec<Pass>| match passes.as_slice() {
        [Pass::Poses { samples, .. }] => samples.to_vec(),
        _ => panic!("expected one pose pass"),
    };
    Ok(samples(pattern.generate(&ctx)?))
}

fn same(a: &[PoseSample], b: &[PoseSample]) {
    assert_eq!(a.len(), b.len());
    for (s, t) in a.iter().zip(b) {
        assert!(s.tip.distance(t.tip) < 1e-9, "{:?} != {:?}", s.tip, t.tip);
        assert!(s.axis.get().distance(t.axis.get()) < 1e-12);
        assert_eq!((s.kind, s.feed), (t.kind, t.feed));
    }
}

#[test]
fn feed_the_inward_step_at_the_edge_and_keep_the_entry_exit_and_tilt_clear() {
    for case in [&upright(), &drafted()] {
        let outside = run(case, FloorTurns::Outside).unwrap();
        for margin in [R - case.width, R - 1e-6] {
            let edge = run(case, FloorTurns::Edge { margin }).unwrap();
            let mut expected = outside.clone();
            // These two independent sections require respectively four
            // and three upright floor strokes. All later strokes tilt.
            let count = if case.mode == Mode::Levels { 4 } else { 3 };
            for i in 1..count {
                let x = case.origin.x
                    + if i % 2 == 1 {
                        SPAN[1] + margin
                    } else {
                        SPAN[0] - margin
                    };
                expected[2 * i - 1].tip.x = x;
                expected[2 * i].tip.x = x;
                expected[2 * i].kind = MoveKind::Cut;
                expected[2 * i].feed = Feed::PerMinute(FEED);
            }
            same(&edge, &expected);
        }
    }
}

#[test]
fn steps_wider_than_the_radius_keep_outside_turns() {
    let wide = wide();
    let outside = run(&wide, FloorTurns::Outside).unwrap();
    assert!(
        outside
            .windows(2)
            .skip(1)
            .step_by(2)
            .any(|p| (p[0].tip.y - p[1].tip.y).abs() > R)
    );
    same(
        &run(&wide, FloorTurns::Edge { margin: 0.5 }).unwrap(),
        &outside,
    );
}

// A fed turn moves inward across the end face of the blank. A column of the
// tool over the blank cuts once its disc passes the previous stroke's edge.
// The span of such columns is the turn's radial engagement. It must respect
// the same lateral limit as the strokes, whatever the step and margin.
#[test]
fn a_fed_turn_never_engages_the_blank_wider_than_the_width() {
    let mut fed = 0;
    for case in [
        upright(),
        drafted(),
        Case {
            width: 2.5,
            ..drafted()
        },
    ] {
        for margin in [0.1, 0.5, 1., R - case.width, 2.5, R - 1e-6] {
            let edge = run(&case, FloorTurns::Edge { margin }).unwrap();
            for p in edge.windows(2) {
                let turn = p[0].tip.x == p[1].tip.x && p[0].tip.y != p[1].tip.y;
                if !turn || p[1].kind != MoveKind::Cut {
                    continue;
                }
                fed += 1;
                let x = p[0].tip.x - case.origin.x;
                let step = p[0].tip.y - p[1].tip.y;
                let engaged: Vec<f64> = (0..=6000)
                    .map(|i| R * (i as f64 / 3000. - 1.))
                    .filter(|u| (SPAN[0]..=SPAN[1]).contains(&(x + u)))
                    .filter(|u| step - R + (R * R - u * u).sqrt() > 1e-9)
                    .collect();
                let span = engaged.last().map_or(0., |u| u - engaged[0]);
                assert!(
                    span <= case.width + R / 3000.,
                    "margin {margin} step {step}: turn engages {span} beyond width {}",
                    case.width
                );
            }
        }
    }
    assert!(fed > 0, "no fed turn remained");
}

#[test]
fn turn_settings_must_be_finite_and_in_range() {
    for margin in [0., -0.1, R, R + 1., f64::NAN, f64::INFINITY] {
        assert!(run(&upright(), FloorTurns::Edge { margin }).is_err());
    }
}

#[test]
fn radius_is_inclusive_and_an_unrepresentable_edge_keeps_the_link() {
    for (width, margin, cut) in [
        (R, 0.5, true),
        (R + 1e-6, 0.5, false),
        (1.2, 0.5, false),
        (R, f64::EPSILON, false),
    ] {
        let case = Case {
            origin: Point3::new(0., 0., 0.),
            outer: 5.225 + 2. * width,
            width,
            ..upright()
        };
        let edge = run(&case, FloorTurns::Edge { margin }).unwrap();
        assert_eq!(edge.len(), 4);
        assert!((edge[1].tip.y - edge[2].tip.y - width).abs() < 1e-12);
        if cut {
            assert_eq!(edge[1].tip.x, SPAN[1] + margin);
            assert_eq!(edge[2].tip.x, edge[1].tip.x);
            assert_eq!(edge[2].kind, MoveKind::Cut);
            assert_eq!(edge[2].feed, Feed::PerMinute(FEED));
        } else {
            same(&edge, &run(&case, FloorTurns::Outside).unwrap());
        }
    }
}
