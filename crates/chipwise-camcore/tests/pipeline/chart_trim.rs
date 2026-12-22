use super::*;
use chipwise_camcore::{
    chart::{Chart as ChartMap, ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    pattern::{ChartPath, LineDirection, ParallelLines, SegmentIntent},
    pipeline::Projection,
    select::{Avoid, AvoidGeometry, Boundary, BoundaryGeometry, ContactDomain, ToolContainment},
};
use chipwise_geom::{
    GeomError, Point2, Polyline2,
    plane2d::{Region2, Seg2},
};

// A parabolic extrusion. At bend=0 this is an affine chart whose level
// metric is constant but whose coordinates are far from perpendicular.
struct Shear {
    sign: f64,
    bend: f64,
}

impl ChartGeometry for Shear {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        Ok(Point2::new(self.sign * (p.x - 2.4 * p.y) * 0.5, 2.0 * p.y))
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let dz = 2.0 * self.bend * q.y;
        Ok(ChartPoint {
            point: Point3::new(
                self.sign * 2.0 * q.x + 1.2 * q.y,
                0.5 * q.y,
                depth + self.bend * q.y * q.y,
            ),
            normal: Unit3::new(Vec3::new(0., -dz, 0.5)).unwrap(),
            metric: Metric2 {
                uu: 4.0,
                uv: 2.4 * self.sign,
                vv: 1.69 + dz * dz,
            },
        })
    }

    fn uniform_metric(&self) -> bool {
        self.bend == 0.0
    }
}

impl ChartMap for Shear {
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        _: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        let vertices = path
            .points()
            .iter()
            .map(|&q| self.lift(q, depth).map(|p| (q, p)))
            .collect::<Result<_, _>>()?;
        let chord_bound_mm = path
            .points()
            .windows(2)
            .map(|p| self.bend.abs() * (p[1].y - p[0].y).powi(2) / 4.0)
            .fold(0., f64::max);
        Ok(LiftedPolyline {
            vertices,
            chord_bound_mm,
        })
    }
}

fn area(offset: f64) -> Selection {
    let outer = Region2::rectangle(Point2::splat(-2.0), Point2::splat(2.0)).unwrap();
    Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(outer.components()[0].outer.clone()),
            tool: ToolContainment::Center,
            offset,
        }],
        ..Selection::default()
    }
}

fn solve(
    map: &dyn ChartMap,
    pattern: &dyn Pattern,
    selection: &Selection,
    typed: bool,
) -> Result<ResolvedOperation, PlanError> {
    let part = box_mesh(Point3::new(-12., -6., -4.), Point3::new(12., 6., -2.));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let cutter = ball();
    let env = env(&bvh, &scene, &cutter, &Admissible::Single(Unit3::Z));
    let base = chart();
    let mut job = op(&base, pattern, &Fixed(Unit3::Z));
    job.chart = map;
    job.projection = Projection::CheckOnlyAnalytic;
    job.depth = 0.;
    let domain = ContactDomain::MESH;
    let mut selected = job.with_selection(selection);
    if typed {
        selected = selected.with_contact_domain(&domain);
    }
    resolve(&selected.as_input(), &env)
}

const AUTO: ParallelLines = ParallelLines {
    angle: 0.,
    stepover: 0.3,
    direction: LineDirection::OneWay,
    extend: 0.,
};

#[test]
fn uniform_skew_uses_physical_offsets_and_perpendicular_row_spacing() {
    for sign in [1., -1.] {
        let result = solve(&Shear { sign, bend: 0.0 }, &AUTO, &area(-0.2), false).unwrap();
        // The inner parallelogram is 1.6 mm high. Its two sloping sides
        // have x - 2.4 y = ±4 and normal length 2.6 before normalization.
        assert_eq!(result.passes.len(), 6);
        for (row, piece) in result.passes.iter().enumerate() {
            let start = piece.samples[0].tip;
            let end = piece.samples.last().unwrap().tip;
            assert!((start.y - (row as f64 - 2.5) * 0.3).abs() < 1e-8);
            assert!((start.y - end.y).abs() < 1e-8);
            let side = 4.0 - 2.6 * 0.2;
            assert!(
                (start.x - 2.4 * start.y + sign * side).abs() < 1e-5,
                "{start:?}"
            );
            assert!((end.x - 2.4 * end.y - sign * side).abs() < 1e-5, "{end:?}");
        }
    }
}

fn line() -> Pass {
    let mut path = ChartPath::new(
        [-2.5, 0., 2.5]
            .windows(2)
            .map(|w| Seg2::Line {
                from: Point2::new(w[0], 0.5),
                to: Point2::new(w[1], 0.5),
            })
            .collect(),
    );
    path.intent = Some(
        [31., 73.]
            .map(|f| SegmentIntent {
                feed: Some(Feed::PerMinute(f)),
                kind: None,
            })
            .to_vec(),
    );
    Pass::Chart {
        info: PassInfo::cut(47, 0.),
        path,
        projection: None,
    }
}

#[test]
fn narrow_round_exclusion_survives_reflection_without_resetting_the_guide_clock() {
    let mut selection = area(0.);
    let disk = Region2::circle(Point2::new(0.23, 0.5), 0.0005).unwrap();
    selection.avoid.push(Avoid {
        name: "retained strip".into(),
        geometry: AvoidGeometry::Boundary {
            contour: disk.components()[0].outer.clone(),
            tool: ToolContainment::Center,
        },
        clearance: 0.,
    });
    let pattern = Passes(vec![line()]);
    for sign in [1., -1.] {
        let map = Shear { sign, bend: 0.3 };
        let result = solve(&map, &pattern, &selection, false).unwrap();
        let typed = solve(&map, &pattern, &selection, true).unwrap();
        assert_eq!(typed.passes, result.passes);
        assert_eq!(result.passes.len(), 2);
        for (piece, (a, b)) in result.passes.iter().zip([(1.0, 5.459), (5.461, 9.0)]) {
            assert_eq!(piece.info.id, 47);
            assert_eq!(piece.split_before, Some(SplitReason::OutsideContainment));
            assert_eq!(piece.split_after, Some(SplitReason::OutsideContainment));
            let clock = piece.guide_parameters.as_ref().unwrap();
            assert!((clock[0] - a).abs() < 1e-9, "{clock:?}");
            assert!((clock.last().unwrap() - b).abs() < 1e-9);
            for (&s, sample) in clock.iter().zip(&piece.samples).skip(1) {
                assert!((sample.tip.x - 0.6 - sign * (s - 5.)).abs() < 1e-9);
                assert_eq!(
                    sample.feed,
                    Feed::PerMinute(if s <= 5. { 31. } else { 73. })
                );
            }
        }
    }
}

#[test]
fn a_bounded_lift_alone_does_not_certify_spacing_or_a_physical_offset() {
    let map = Shear {
        sign: 1.,
        bend: 0.3,
    };
    let spacing = solve(&map, &AUTO, &area(0.), false).unwrap_err();
    assert!(spacing.message.contains("physical stepover"));
    let pattern = Passes(vec![line()]);
    let offset = solve(&map, &pattern, &area(0.1), false).unwrap_err();
    assert!(offset.message.contains("uniform metric"));
    let mut wear = line();
    if let Pass::Chart { info, .. } = &mut wear {
        info.prepared_entry = true;
    }
    let trim = solve(&map, &Passes(vec![wear]), &area(0.), false).unwrap_err();
    assert!(trim.message.contains("prepared entry"));
}

// A provider must preserve every authored endpoint and declare a finite
// bound. Neither a regular metric nor two plausible endpoints replace it.
struct BadLift(bool);

impl ChartGeometry for BadLift {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        Ok(p.truncate())
    }
    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        Ok(ChartPoint {
            point: q.extend(depth),
            normal: Unit3::Z,
            metric: Metric2::IDENTITY,
        })
    }
}

impl ChartMap for BadLift {
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        _: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        let mut points = path.points().to_vec();
        if self.0 {
            points[1].x += 0.1;
        }
        Ok(LiftedPolyline {
            vertices: points
                .into_iter()
                .map(|q| self.lift(q, depth).map(|p| (q, p)))
                .collect::<Result<_, _>>()?,
            chord_bound_mm: if self.0 { 0.0 } else { f64::NAN },
        })
    }
}

#[test]
fn malformed_lift_is_not_a_certificate_for_the_selected_interval() {
    for displaced_endpoint in [true, false] {
        let err = solve(
            &BadLift(displaced_endpoint),
            &Passes(vec![line()]),
            &area(0.),
            false,
        )
        .unwrap_err();
        assert_eq!(err.stage, Stage::Chart);
        assert_eq!(err.kind, PlanErrorKind::ToleranceNotAchievable);
    }
}
