mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::{channel, channel_of_length, drafted_channel};
use chipwise_camcore::{
    pattern::{Pass, Pattern, PatternCtx},
    select::{Selection, Target},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Aabb3, Bvh, FaceId, Point2, Point3, plane2d::Region2};
use chipwise_ops_surface::{
    pencil::Pencil,
    rest::{ReferenceTool, RestSettings, RestSource},
};

#[test]
fn pencil_traces_the_sharp_and_small_fillet_bisectors() {
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        ..support::context(&chart, &cutter)
    };
    for fillet in [0.0, 0.3, 2.97] {
        let part = channel(fillet).unwrap();
        let bvh = Bvh::new(&part);
        let notes = Mutex::new(Vec::new());
        let pattern = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let passes = pattern.generate(&ctx).unwrap();
        let tips: Vec<Point3> = passes
            .into_iter()
            .filter_map(|pass| match pass {
                Pass::Poses { samples, .. } => Some(samples.into_iter().map(|sample| sample.tip)),
                _ => None,
            })
            .flatten()
            .filter(|tip| tip.x.abs() < 3.0)
            .collect();
        if fillet > 1.0 {
            assert!(tips.is_empty(), "{tips:?}");
        } else {
            assert!(tips.len() >= 25, "{fillet}: {tips:?} {notes:?}");
            assert!(
                tips.iter()
                    .all(|tip| (tip.y.abs() - 2.3).abs() < 0.015 && tip.z.abs() < 0.015)
            );
        }
    }
}

#[test]
fn pencil_bisector_follows_the_tilted_chart_and_face_selection() {
    use chipwise_camcore::chart::PlaneChart;
    use chipwise_geom::{Chart, Part, PointIn, Rigid, glam::DQuat};

    let part = channel(0.3).unwrap();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_rotation_z(40.0_f64.to_radians())
            * DQuat::from_rotation_x(25.0_f64.to_radians()),
    ] {
        let rigid =
            Rigid::<Part, Part>::from_rotation_translation(rotation, Point3::new(3.0, 1.0, 2.0))
                .unwrap();
        let part = part.transformed(&rigid).unwrap();
        let frame =
            Rigid::<Chart, Part>::from_rotation_translation(rotation, Point3::new(3.0, 1.0, 2.0))
                .unwrap();
        let chart = PlaneChart::new(frame);
        let bvh = Bvh::new(&part);
        let notes = Mutex::new(Vec::new());
        let ctx = PatternCtx {
            depth: -0.005,
            ..support::context(&chart, &cutter)
        };
        let pattern = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let passes = pattern
            .generate_selected(
                &ctx,
                &Selection {
                    target: Target::Faces(vec![FaceId(2)]),
                    ..Selection::default()
                },
                None,
            )
            .unwrap();
        let mut count = 0;
        for pass in passes {
            let Pass::Poses { samples, .. } = pass else {
                continue;
            };
            for sample in samples {
                let tip = frame
                    .inverse()
                    .apply_point(PointIn::new(sample.tip))
                    .into_inner();
                if tip.x.abs() > 3.0 {
                    continue;
                }
                assert_eq!(sample.tag.source, [2]);
                assert!(
                    (tip.y + 2.3).abs() < 0.015 && tip.z.abs() < 0.015,
                    "{tip:?}"
                );
                count += 1;
            }
        }
        assert!(count >= 25, "{rotation:?} {count}");
    }
}

#[test]
fn pencil_keeps_bisector_tips_on_a_rotated_floor_and_drops_them_below_it() {
    use chipwise_camcore::chart::PlaneChart;
    use chipwise_geom::{Chart, Part, PointIn, Rigid, glam::DQuat};

    let rotation = DQuat::from_rotation_y(-35.0_f64.to_radians())
        * DQuat::from_rotation_z(115.0_f64.to_radians());
    let translation = Point3::new(-47.5, 23.25, 11.0);
    let rigid = Rigid::<Part, Part>::from_rotation_translation(rotation, translation).unwrap();
    let part = channel(0.3).unwrap().transformed(&rigid).unwrap();
    let frame = Rigid::<Chart, Part>::from_rotation_translation(rotation, translation).unwrap();
    let chart = PlaneChart::new(frame);
    let bvh = Bvh::new(&part);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    // The ball rests on the channel floor, so its tips lie exactly at zero.
    for (depth, traced) in [(0.0, true), (1e-4, false)] {
        let notes = Mutex::new(Vec::new());
        let ctx = PatternCtx {
            depth,
            ..support::context(&chart, &cutter)
        };
        let pattern = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let tips: Vec<Point3> = pattern
            .generate(&ctx)
            .unwrap()
            .into_iter()
            .filter_map(|pass| match pass {
                Pass::Poses { samples, .. } => Some(samples.into_iter().map(|sample| sample.tip)),
                _ => None,
            })
            .flatten()
            .map(|tip| frame.inverse().apply_point(PointIn::new(tip)).into_inner())
            .filter(|tip| tip.x.abs() < 3.0)
            .collect();
        if traced {
            assert!(tips.len() >= 25, "{depth}: {tips:?} {notes:?}");
            assert!(
                tips.iter()
                    .all(|tip| (tip.y.abs() - 2.3).abs() < 0.015 && tip.z.abs() < 0.015),
                "{tips:?}"
            );
        } else {
            assert!(tips.is_empty(), "{depth}: {tips:?}");
        }
    }
}

#[test]
fn small_ball_cuts_the_drafted_fillet_after_an_oversized_ball() {
    let bisector = (90.0_f64 - 8.0).to_radians() * 0.5;
    let wall_to_centre = bisector.tan();
    let prior_row = 5.0 - 3.0 * wall_to_centre;
    let stock = support::prior_ball_sweeps(
        Aabb3 {
            min: Point3::new(-5.0, -7.5, -1.0),
            max: Point3::new(5.0, 7.5, 3.0),
        },
        6.0,
        &[-prior_row, 0.0, prior_row],
    );
    let part = drafted_channel().unwrap();
    let bvh = Bvh::new(&part);
    let notes = Mutex::new(Vec::new());
    let cutter = Cutter::new(CutterShape::Ball { diameter: 3.0 }, 3.0).unwrap();
    let chart = support::chart();
    let region = Region2::rectangle(Point2::new(-3.5, -4.0), Point2::new(3.5, -2.5)).unwrap();
    let ctx = PatternCtx {
        region: Some(&region),
        stock: Some(&stock),
        ..support::context(&chart, &cutter)
    };
    let expected_y = -5.0 + 2.0 * wall_to_centre - 0.5 * bisector.sin();
    let expected_z = 0.5 * (1.0 - bisector.cos());
    for source in [
        RestSource::InProcess,
        RestSource::Reference(ReferenceTool {
            diameter_mm: 6.0,
            corner_radius_mm: 3.0,
            allowance_mm: 0.0,
        }),
    ] {
        let pattern = Pencil {
            part: &bvh,
            settings: RestSettings {
                source,
                ..support::reference()
            },
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let passes = pattern
            .generate_selected(
                &ctx,
                &Selection {
                    target: Target::Faces(vec![FaceId(3)]),
                    ..Selection::default()
                },
                Some(&region),
            )
            .unwrap();
        assert_eq!(passes.len(), 1, "{source:?} {notes:?}");
        let Pass::Poses { samples, .. } = &passes[0] else {
            panic!("expected a located pencil pass");
        };
        assert!(samples.len() >= 25, "{source:?} {samples:?}");
        assert!(
            samples.iter().all(|sample| {
                sample.tag.source == [3]
                    && (sample.tip.y - expected_y).abs() < 0.015
                    && (sample.tip.z - expected_z).abs() < 0.015
            }),
            "{source:?} {samples:?}"
        );
    }
}

#[test]
fn a_crease_shorter_than_the_ball_radius_is_not_a_pencil_pass() {
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        ..support::context(&chart, &cutter)
    };
    for (length, traced) in [(0.4, false), (2.0, true)] {
        let part = channel_of_length(0.0, length).unwrap();
        let bvh = Bvh::new(&part);
        let notes = Mutex::new(Vec::new());
        let pattern = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let passes = pattern.generate(&ctx).unwrap();
        assert_eq!(
            !passes.is_empty(),
            traced,
            "{length}: {} passes",
            passes.len()
        );
    }
}

/// Pencil checks its cutter and spacing before it reads the residue's plane,
/// so a zero stepover or a flat cutter is invalid on any chart, while a
/// cylinder chart with valid parameters is unsupported, located at the
/// chart origin.
#[test]
fn pencil_invalid_parameters_before_an_unsupported_chart() {
    use chipwise_camcore::{
        chart::{Chart, ChartGeometry, CylinderChart},
        pipeline::{PlanErrorKind, Stage},
    };
    use chipwise_geom::Unit3;

    let part = channel(0.3).unwrap();
    let bvh = Bvh::new(&part);
    let plane = support::chart();
    let cylinder = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
    let ball = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    let flat = Cutter::new(CutterShape::Flat { diameter: 1.4 }, 3.0).unwrap();
    let notes = Mutex::new(Vec::new());
    let refusal = |chart: &dyn Chart, cutter: &Cutter, stepover_mm| {
        let error = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm,
            cut_feed: 100.0,
            notes: &notes,
        }
        .generate(&PatternCtx {
            chart,
            ..support::context(&plane, cutter)
        })
        .unwrap_err();
        (error.stage, error.kind)
    };
    let invalid = (Stage::Pattern, PlanErrorKind::InvalidInput);
    for chart in [&plane as &dyn Chart, &cylinder] {
        assert_eq!(refusal(chart, &ball, 0.0), invalid);
        assert_eq!(refusal(chart, &flat, 0.2), invalid);
    }
    let error = Pencil {
        part: &bvh,
        settings: support::reference(),
        offset_passes: 0,
        stepover_mm: 0.2,
        cut_feed: 100.0,
        notes: &notes,
    }
    .generate(&PatternCtx {
        chart: &cylinder,
        ..support::context(&plane, &ball)
    })
    .unwrap_err();
    assert_eq!(error.finding().code.as_str(), "plan.unsupported_chart");
    assert_eq!(
        (error.stage, error.kind, error.location),
        (
            Stage::Pattern,
            PlanErrorKind::UnsupportedChart,
            Some(cylinder.lift(Point2::ZERO, 0.0).unwrap().point)
        )
    );
}
