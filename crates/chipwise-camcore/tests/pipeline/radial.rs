use super::*;
use chipwise_camcore::{
    chart::{Chart as ChartMap, ChartGeometry, CylinderChart, LiftedPolyline},
    select::ContactDomain,
};
use chipwise_geom::{GeomError, Point2, Polyline2};

fn solve(
    chart: &dyn ChartMap,
    ends: [Point3; 2],
    selection: &Selection,
) -> Result<ResolvedOperation, PlanError> {
    let part = box_mesh(Point3::new(-4., -4., -1.), Point3::new(4., 4., 0.));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let cutter = ball();
    let env = env(&bvh, &scene, &cutter, &Admissible::Single(Unit3::Z));
    let poses = Passes(vec![Pass::Poses {
        info: PassInfo::cut(27, 0.),
        samples: ends
            .map(|tip| PoseSample {
                contact: Some(Contact {
                    point: tip,
                    normal: Unit3::Z,
                }),
                ..explicit(tip)
            })
            .to_vec(),
    }]);
    let base = super::chart();
    let mut job = op(&base, &poses, &Fixed(Unit3::Z));
    job.chart = chart;
    job.depth = 0.;
    resolve(
        &job.with_selection(selection)
            .with_contact_domain(ContactDomain::mesh())
            .as_input(),
        &env,
    )
}

fn compare(
    result: ResolvedOperation,
    expect: &[[f64; 2]],
    line: impl Fn(f64) -> Point3,
    reverse: bool,
) {
    assert_eq!(result.passes.len(), expect.len(), "{:?}", result.passes);
    let mut intervals = expect.to_vec();
    if reverse {
        intervals.reverse();
        for pair in &mut intervals {
            pair.reverse();
        }
    }
    for (pass, interval) in result.passes.iter().zip(intervals) {
        let tips = [pass.samples.first().unwrap(), pass.samples.last().unwrap()];
        for (p, t) in tips.into_iter().zip(interval) {
            assert!(
                p.tip.distance(line(t)) < 1e-9,
                "{:?} vs {:?}",
                p.tip,
                line(t)
            );
            assert_eq!(p.contact.unwrap().point, p.tip);
            assert_eq!(p.axis, Unit3::Z);
            assert_eq!(p.feed, Feed::PerMinute(100.));
        }
    }
}

#[test]
fn annulus_and_slope_each_cross_one_sparse_track_four_times() {
    let center = Point3::new(0.23, -0.17, 0.);
    let h = |s: f64| (4. + s * s).sqrt() - 2.;
    let slope = |s: f64| chipwise_trig::atan(0.5 * s);
    for u in [Vec3::X, Vec3::new(0.6, 0.8, 0.)] {
        let axis = u.cross(Vec3::Z);
        let line = |s: f64| center + u * s + axis * (0.27 * s + 0.32);
        for reverse in [false, true] {
            let mut ends = [line(-2.5), line(2.5)];
            if reverse {
                ends.reverse();
            }
            let chart = CylinderChart::with_seam(
                center - 2. * Vec3::Z,
                Unit3::new(if reverse { -axis } else { axis }).unwrap(),
                2.,
                if reverse {
                    Unit3::new(u).unwrap()
                } else {
                    Unit3::Z
                },
            )
            .unwrap();
            let height = Some((h(0.42), h(1.6)));
            let angle = Some((slope(0.92), slope(2.2)));
            for (height, slope, inner, outer) in [
                (height, None, 0.42, 1.6),
                (None, angle, 0.92, 2.2),
                (height, angle, 0.92, 1.6),
                // Both endpoints satisfy the limit. The center does not.
                (Some((h(0.24), 2.)), None, 0.24, 2.5),
                (None, Some((slope(0.24), 1.5)), 0.24, 2.5),
            ] {
                let selected = Selection {
                    height,
                    slope,
                    ..Default::default()
                };
                let result = solve(&chart, ends, &selected).unwrap();
                compare(result, &[[-outer, -inner], [inner, outer]], line, reverse);
            }
            for selection in [
                Selection {
                    height: Some((-1.0, -0.001)),
                    ..Default::default()
                },
                Selection {
                    height: Some((h(0.80), h(1.0))),
                    slope: Some((0., slope(0.7))),
                    ..Default::default()
                },
                Selection {
                    height: Some((-0.1, 0.0)),
                    ..Default::default()
                },
            ] {
                assert!(solve(&chart, ends, &selection).is_err());
            }
        }
    }
}

#[test]
fn tilted_chart_has_different_angular_and_radial_turning_points() {
    // Projecting onto the axis-normal plane gives r=(0.8x−1.5, 0.5x).
    // The closest approach is at x=1.2/0.89. The least angle to +Z is
    // instead at x=0. The slope limit gives |0.5x| <= (1.5−0.8x)/4.
    let u = Unit3::new(Vec3::new(0.8, 0., -0.6)).unwrap();
    let chart = CylinderChart::with_seam(
        u.get() * 1.5,
        Unit3::new(Vec3::new(0.6, 0., 0.8)).unwrap(),
        1.,
        u,
    )
    .unwrap();
    let line = |x: f64| Point3::new(x, 0.5 * x, 0.);
    let bound = chipwise_trig::acos(0.6_f64 / (1.0 + 0.25_f64.powi(2)).sqrt());
    let slope = Some((0., bound));
    for reverse in [false, true] {
        let mut ends = [line(-2.), line(2.)];
        if reverse {
            ends.reverse();
        }
        let selected = Selection {
            slope,
            ..Default::default()
        };
        compare(
            solve(&chart, ends, &selected).unwrap(),
            &[[-1.25, 0.375 / 0.7]],
            line,
            reverse,
        );
        let p = line(0.2);
        let height = Some((((0.8 * p.x - 1.5).powi(2) + p.y * p.y).sqrt() - 1., 4.));
        compare(
            solve(&chart, ends, &Selection { height, ..selected }).unwrap(),
            &[[-1.25, 0.2]],
            line,
            reverse,
        );
    }
}

// Isolated point and chord lifts do not bound the inverse or normal field
// between contact witnesses. The custom chart withholds standard geometry.
struct Opaque(PlaneChart);
impl ChartGeometry for Opaque {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        self.0.to_chart(p)
    }
    fn lift(&self, q: Point2, d: f64) -> Result<chipwise_camcore::chart::ChartPoint, GeomError> {
        self.0.lift(q, d)
    }
}
impl ChartMap for Opaque {
    fn lift_polyline(&self, p: &Polyline2, d: f64, t: f64) -> Result<LiftedPolyline, GeomError> {
        self.0.lift_polyline(p, d, t)
    }
}
#[test]
fn contact_does_not_infer_a_level_field_from_custom_point_queries() {
    let selection = Selection {
        height: Some((-1., 1.)),
        ..Default::default()
    };
    let error = solve(&Opaque(chart()), [-Vec3::X, Vec3::X], &selection).unwrap_err();
    assert_eq!(error.stage, Stage::Contact);
    assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
    assert!(error.message.contains("continuous height"));
}

#[test]
fn empty_slope_band_needs_a_whole_drive_proof_in_the_actual_frame() {
    // An axis-aligned box has no 45 degree facets. Tilting the chart
    // changes that fact, even though no physical vertex or pose changed.
    let band = Selection {
        slope: Some((0.74, 0.81)),
        ..Selection::default()
    };
    let ends = [-1., 1.].map(|x| Point3::new(x, 0., 0.));
    let empty = solve(&chart(), ends, &band).unwrap_err();
    assert_eq!(empty.kind, PlanErrorKind::RegionEmpty);
    let tilted = PlaneChart::new(
        Rigid::<Chart, Part>::from_rotation_translation(
            DQuat::from_rotation_y(std::f64::consts::FRAC_PI_4),
            Vec3::ZERO,
        )
        .unwrap(),
    );
    let actual = solve(&tilted, ends, &band).unwrap();
    assert_eq!(actual.passes.len(), 1);
    // A chord leaving the actual facet cannot borrow that exclusion.
    let unsupported = [ends[0], Point3::new(4.5, 0., 0.)];
    let partial = solve(&tilted, unsupported, &band).unwrap();
    assert_eq!(partial.passes.len(), 1);
    let end = partial.passes[0].samples.last().unwrap();
    assert!((end.tip.x - 4.).abs() < 1e-12);
    assert!(matches!(
        partial.trimmed.first_uncertain_track,
        Some((27, _, chipwise_camcore::select::TrackBreak::Gap))
    ));
}

#[test]
fn cylinder_empty_band_requires_actual_coverage() {
    // A line on the top of a box seen from a horizontal cylinder axis.
    // The normal angle lies between zero and atan(1/2) on the whole line.
    let cylinder = CylinderChart::with_seam(-2. * Vec3::Z, Unit3::X, 2., Unit3::Z).unwrap();
    let line = |x| [-1., 1.].map(|y| Point3::new(x, y, 0.));
    let band = Selection {
        slope: Some((0.74, 0.81)),
        ..Selection::default()
    };
    let excluded = solve(&cylinder, line(0.), &band).unwrap_err();
    assert_eq!(excluded.kind, PlanErrorKind::MotionRemoved);
    // Two measured poses and their incoming chord.
    assert_eq!(excluded.outside_selection.unwrap().slope, 3);
    // Same normal angles, but the line beyond the end has no support.
    // The empty-band proof must not conceal this gap.
    let missing = solve(&cylinder, line(5.), &band).unwrap_err();
    assert_eq!(missing.kind, PlanErrorKind::ToleranceNotAchievable);
    assert!(missing.outside_selection.is_none());
}
