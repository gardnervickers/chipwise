use std::{collections::BTreeMap, f64::consts::PI};

use chipwise_camcheck::gate::Gate;
use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Rigid, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_kinematics::Pose;
use chipwise_sim::{
    stock::{
        PoseMove, Settings, StockShape,
        planning::{ProfileSlab, SlabRadius, sweep},
    },
    tool::Component,
};
use chipwise_toolpath::OpId;

use super::*;

#[test]
fn recovery_without_load_steering_fails_the_independent_engagement_gate() {
    let radius = 1.5;
    let depth = 0.5;
    let target = 45.0_f64.to_radians();
    let minimum = Point2::splat(-4.0);
    let maximum = Point2::splat(4.0);
    let stock = Region2::rectangle(minimum, maximum).unwrap();
    let centre = Region2::rectangle(Point2::new(-0.5, -0.005), Point2::new(2.5, 0.005)).unwrap();
    let chart = PlaneChart::new(Rigid::from_axes(Vec3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let cutter = Cutter::new(
        CutterShape::Flat {
            diameter: 2.0 * radius,
        },
        2.0,
    )
    .unwrap();
    let tolerance = ToleranceBudget::roughing();
    let ctx = PatternCtx {
        op: &OpId("recovery-slot".into()),
        chart: &chart,
        region: None,
        cutter: &cutter,
        tolerance: &tolerance,
        stock: None,
        depth,
        cancellation: &CancellationToken::default(),
    };
    let initialize = || {
        let mut raster = Raster::new(&stock, &centre, radius, 0.30, target, true, 0.05).unwrap();
        let mut branch = ComponentPass {
            points: Vec::new(),
            trail: Trail::default(),
            cut_count: 0,
            depth,
            shortcut: None,
            used_shortcuts: false,
        };
        // A previous entry cleared one tool footprint in the narrow corridor.
        raster.stamp(Point2::ZERO, Point2::ZERO);
        branch.start(Point2::ZERO, MoveKind::Ramp);
        (raster, branch)
    };
    let (mut raster, mut branch) = initialize();
    branch
        .steer(&ctx, &mut raster, &stock, true, 200, None)
        .unwrap();
    assert_eq!(branch.cut_count, 0, "a fresh slot has no legal side cut");

    let (mut raster, mut branch) = initialize();
    branch
        .steer_with(
            &ctx,
            &mut raster,
            2,
            200,
            |stock, from, _| {
                let end = from + Point2::X * 0.25;
                (stock.legal(from, end) && !stock.swept_clear(from, end)).then_some(end)
            },
            |_| false,
        )
        .unwrap();
    assert!(branch.cut_count > 0);
    assert_eq!(branch.points[1].kind, MoveKind::Cut);

    let pose = |at: Point2, height: f64| Pose {
        tip: at.extend(height).to_array(),
        axis: Unit3::Z.get().to_array(),
    };
    let movement = |from, to, t0| PoseMove {
        from,
        to,
        rapid: false,
        tool: Some(1),
        op: Some(0),
        line: 0,
        t0,
        t1: t0 + 1.0,
    };
    let from = branch.points[0].at;
    let to = branch.points[1].at;
    let history = sweep(
        &[
            movement(pose(from, 1.2), pose(from, depth), 0.0),
            movement(pose(from, depth), pose(to, depth), 1.0),
        ],
        StockShape::Box {
            min: minimum.extend(0.0).to_array(),
            max: maximum.extend(1.0).to_array(),
        },
        &BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 2.0],
                radius: SlabRadius::Linear {
                    low: radius,
                    high: radius,
                },
                component: Component::Cutter,
            }],
        )]),
        Settings {
            spacing: Some(0.1),
            ..Settings::default()
        },
        None,
    )
    .unwrap()
    .stock
    .engagement_replay();
    let middle = from.lerp(to, 0.5);
    let peak = (0..180)
        .filter(|&degree| {
            let angle = (f64::from(degree) + 0.5) * PI / 180.0 - PI / 2.0;
            let (sin, cos) = trig::sin_cos(angle);
            let contact = middle + radius * Point2::new(cos, sin);
            !history.removed_before(contact.extend(depth + 1e-4).to_array(), 1.5)
        })
        .count() as f64;
    assert_eq!(peak, 180.0);
    assert!(
        !Gate::at_most(
            "engagement",
            "peak_deg",
            Some(peak),
            target.to_degrees() * 1.1,
            None
        )
        .pass
    );
}

#[test]
fn skipping_wall_join_handling_fails_the_cut_radius_gate() {
    let region = Region2::rectangle(Point2::splat(-4.0), Point2::splat(4.0)).unwrap();
    let radius = 1.5;
    let wall = [Point2::ZERO, Point2::new(0.0, 0.25), Point2::new(2.0, 0.25)];
    let incoming = Region2::rectangle(Point2::splat(-4.0), Point2::new(4.0, -1.3)).unwrap();
    let plan = |bypass| {
        let mut stock =
            Raster::new(&incoming, &region, radius, 0.30, PI / 4.0, true, 0.05).unwrap();
        let mut branch = ComponentPass {
            points: Vec::new(),
            trail: Trail::default(),
            cut_count: 0,
            depth: 0.5,
            shortcut: None,
            used_shortcuts: false,
        };
        branch.start(Point2::new(-0.25, 0.0), MoveKind::Cut);
        if bypass {
            branch.trace_wall_with(&mut stock, &wall, 0, 0, 1, |_, _, _| true);
        } else {
            branch.trace_wall(&mut stock, &wall, 0, 0, 1, radius);
        }
        branch.points
    };
    let minimum = |moves: &[ChartMove]| {
        moves
            .windows(3)
            .filter(|pair| pair[1].kind == MoveKind::Cut && pair[2].kind == MoveKind::Cut)
            .filter_map(|pair| {
                let [a, b, c] = [pair[0].at, pair[1].at, pair[2].at];
                let area = 0.5 * (b - a).perp_dot(c - a).abs();
                (area > 0.0).then(|| a.distance(b) * b.distance(c) * c.distance(a) / (4.0 * area))
            })
            .reduce(f64::min)
    };
    let normal = plan(false);
    assert!(normal.iter().any(|point| point.kind == MoveKind::Link));
    assert!(minimum(&normal).is_none_or(|minimum| minimum >= radius / 2.0));
    let faulty = plan(true);
    assert_eq!(faulty.len(), 3);
    let measured = minimum(&faulty).unwrap();
    assert!((measured - 0.25 / 2.0_f64.sqrt()).abs() < 1e-12);
    assert!(
        !Gate::at_most(
            "minimum-cut-radius",
            "radius_deficit_mm",
            Some(radius / 2.0 - measured),
            0.0,
            None
        )
        .pass
    );
}

#[test]
fn compaction_keeps_the_link_stations_and_the_cut_sweep() {
    let region = Region2::rectangle(Point2::splat(-4.0), Point2::splat(6.0)).unwrap();
    let stock = Raster::new(&region, &region, 1.5, 0.30, PI / 4.0, true, 0.05).unwrap();
    let points = |bend| {
        [(0.0, 0.0), (1.0, bend), (2.0, 0.0), (3.0, 0.0), (2.0, 0.0)]
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| ChartMove {
                at: Point2::new(x, y),
                depth: 0.0,
                kind: if i == 4 {
                    MoveKind::Link
                } else {
                    MoveKind::Cut
                },
            })
            .collect()
    };
    let compact = compact_straights(points(0.0), &stock, 0.005, 1.5);
    assert_eq!(
        compact.iter().map(|point| point.at.x).collect::<Vec<_>>(),
        [0.0, 2.0, 3.0, 2.0]
    );
    assert_eq!(
        compact_straights(points(0.001), &stock, 0.005, 1.5).len(),
        5
    );
}
