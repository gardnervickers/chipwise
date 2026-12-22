use super::*;
use chipwise_camcore::{
    chart::{Chart as ChartMap, ChartGeometry, CylinderChart, StandardChart},
    pattern::ChartPath,
    pipeline::{Linker, Projection},
    select::{Boundary, BoundaryGeometry, Selection, Target, ToolContainment},
};
use chipwise_contact::LocateQuery;
use chipwise_geom::{
    Aabb2, Point2,
    plane2d::{Contour2, Region2, Seg2},
    region::restrict_faces,
};

struct RegionContours;

impl Pattern for RegionContours {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(ctx
            .region
            .unwrap()
            .components()
            .iter()
            .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
            .enumerate()
            .map(|(index, contour)| Pass::Chart {
                info: PassInfo::cut(index as u32, ctx.depth),
                path: ChartPath::new(contour.segments().to_vec()),
                projection: None,
            })
            .collect())
    }
}

#[test]
fn containment_offsets_the_center_path_on_planes_and_across_the_cylinder_seam() {
    let domain = Aabb2::from_points([Point2::splat(-6.0), Point2::splat(6.0)]);
    let plane = chart().with_domain(domain).unwrap();
    let tilted = PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::from_rotation_x(30.0_f64.to_radians()), Vec3::ZERO)
            .unwrap(),
    )
    .with_domain(domain)
    .unwrap();
    let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 8.0, Unit3::Z)
        .unwrap()
        .with_domain(domain)
        .unwrap();
    let center = Point2::new(0.0, 0.2);
    let contour = Region2::circle(center, 2.0).unwrap().components()[0]
        .outer
        .clone();
    let part = box_mesh(Point3::splat(-52.0), Point3::splat(-51.0));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let cutter = assembly(CutterShape::Flat { diameter: 1.0 });
    let tilt_axis = Unit3::new(DQuat::from_rotation_x(30.0_f64.to_radians()) * Vec3::Z).unwrap();
    for (chart, admissible) in [
        (&plane as &dyn ChartMap, Admissible::Single(Unit3::Z)),
        (&tilted, Admissible::Single(tilt_axis)),
        (&cylinder, Admissible::GreatCircle { normal: Unit3::X }),
    ] {
        let env = env(&bvh, &scene, &cutter, &admissible);
        let radius_tolerance = if matches!(chart.standard(), Some(StandardChart::Cylinder { .. })) {
            BUDGET.share(ToleranceStage::Tessellation)
        } else {
            1.0e-5
        };
        for (tool, expected) in [
            (ToolContainment::Center, 2.25),
            (ToolContainment::Inside, 1.25),
            (ToolContainment::Overhang, 2.75),
            (ToolContainment::Outside, 2.75),
            (ToolContainment::On, 2.25),
        ] {
            let select = Selection {
                containment: vec![Boundary {
                    geometry: BoundaryGeometry::Chart(contour.clone()),
                    tool,
                    offset: 0.25,
                }],
                ..Selection::default()
            };
            let mut job = op(&plane, &RegionContours, &ChartNormal);
            job.chart = chart;
            job.depth = 0.0;
            job.projection = Projection::CheckOnly;
            let selected = job.with_selection(&select);
            let resolved = resolve(&selected.as_input(), &env).unwrap();
            let is_on_expected_circle = |tip| {
                let uv = chart.unwrap_near(chart.to_chart(tip).unwrap(), center);
                (uv.distance(center) - expected).abs() < radius_tolerance
            };
            let pass = resolved
                .passes
                .iter()
                .find(|pass| {
                    pass.samples
                        .iter()
                        .all(|sample| is_on_expected_circle(sample.tip))
                })
                .unwrap_or_else(|| {
                    panic!(
                        "no contour at radius {expected} for {tool:?} on {:?}",
                        chart.standard()
                    )
                });
            assert_eq!(
                pass.samples.first().unwrap().tip,
                pass.samples.last().unwrap().tip
            );
        }
    }
}

#[test]
fn tilted_cutter_flutes_cannot_cross_compensated_inside_or_outside_boundaries() {
    let part = box_mesh(Point3::splat(-52.0), Point3::splat(-51.0));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let assembly = assembly(CutterShape::Flat { diameter: 1.0 });
    let chart = chart();
    let boundary = Region2::rectangle(Point2::splat(-5.0), Point2::splat(5.0)).unwrap();
    let contour = &boundary.components()[0].outer;
    for (mode, x0, x1, tilt) in [
        (ToolContainment::Inside, 0.0, 4.45, 30.0_f64),
        (ToolContainment::Outside, 9.0, 5.55, -30.0_f64),
    ] {
        let axis = Unit3::new(DQuat::from_rotation_y(tilt.to_radians()) * Vec3::Z).unwrap();
        let admissible = Admissible::Single(axis);
        let env = env(&bvh, &scene, &assembly, &admissible);
        let policy = Fixed(axis);
        let pass = guide(&[Point3::new(x0, 0.0, 0.0), Point3::new(x1, 0.0, 0.0)]);
        let mut job = op(&chart, &pass, &policy);
        job.projection = Projection::CheckOnly;
        let selected = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::Chart(contour.clone()),
                tool: mode,
                offset: 0.0,
            }],
            ..Selection::default()
        };
        let result = resolve(&job.with_selection(&selected).as_input(), &env).unwrap();
        let outside = mode == ToolContainment::Outside;
        let reach = 4.0 * axis.get().x.abs() + 0.5 * axis.get().z;
        assert!(
            result
                .passes
                .iter()
                .any(|pass| { pass.split_after == Some(SplitReason::OutsideContainment) })
        );
        for pass in result.passes {
            for pair in pass.samples.windows(2) {
                for i in 0..=20 {
                    let x = pair[0].tip.lerp(pair[1].tip, f64::from(i) / 20.0).x;
                    if outside {
                        assert!(x - reach >= 5.0);
                    } else {
                        assert!(x + reach <= 5.0);
                    }
                }
            }
        }
    }
}

#[test]
fn target_face_selection_keeps_only_slope_contact_and_checks_the_whole_part() {
    let shoulder_height = 0.65;
    let profile = [
        (-3.0, -1.0),
        (3.0, -1.0),
        (3.0, 1.5),
        (0.0, 0.0),
        (0.0, shoulder_height),
        (-3.0, shoulder_height),
    ];
    let vertices = profile
        .into_iter()
        .flat_map(|(x, z)| [-2.0, 2.0].map(move |y| Point3::new(x, y, z)))
        .collect();
    let flat = FaceId(1);
    let slope = FaceId(2);
    let mut triangles = Vec::new();
    let mut face_of = Vec::new();
    // Keep the selected triangles first so their indices and face IDs
    // still identify the slope after materializing a target-only mesh.
    for i in [2_u32, 3, 4, 5, 0, 1] {
        let a = 2 * i;
        let b = 2 * ((i + 1) % 6);
        triangles.extend([[a, a + 1, b], [a + 1, b + 1, b]]);
        face_of.extend([if i == 2 { slope } else { flat }; 2]);
    }
    for [a, b, c] in [[0, 1, 3], [1, 2, 3], [0, 3, 4], [0, 4, 5]] {
        triangles.extend([[2 * a, 2 * b, 2 * c], [2 * a + 1, 2 * c + 1, 2 * b + 1]]);
        face_of.extend([flat; 2]);
    }
    let part = TriMesh::new(
        vertices,
        triangles,
        face_of,
        [flat, slope]
            .map(|id| FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            })
            .to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(part.is_closed());
    let neighbour = box_mesh(
        Point3::new(-3.0, -2.0, -1.0),
        Point3::new(0.0, 2.0, shoulder_height),
    );
    let neighbour_scene = scene(&neighbour);
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let assembly = ball();
    let neighbour_gouge = |tip| {
        gouge(
            &neighbour_scene,
            &assembly,
            ToolPose {
                tip,
                axis: Unit3::Z,
            },
            1e-4,
        )
        .unwrap()
    };
    let admissible = Admissible::Single(Unit3::Z);
    let mut env = env(&bvh, &scene, &assembly, &admissible);
    let chart = chart();
    let pass = guide(&[Point3::new(-2.5, 0.0, -1.0), Point3::new(2.5, 0.0, -1.0)]);
    let job = op(&chart, &pass, &Fixed(Unit3::Z));
    let selection = Selection {
        target: Target::Faces(vec![slope]),
        ..Selection::default()
    };
    let attached = job.with_selection(&selection);
    let selected_job = attached.as_input();

    // This guide station is inside the slope's projection, yet the ball
    // reaches into the raised shoulder when only the slope is located.
    let target = restrict_faces(&part, &[slope]).materialize(&part).unwrap();
    assert_eq!(target.face_of(), &part.face_of()[..2]);
    let target_bvh = Bvh::new(&target);
    let query = LocateQuery::axial(Point3::new(0.2, 0.0, -1.0), Unit3::Z, 0.0, 6.0);
    let locate = |bvh| {
        Locator::new(bvh, assembly.cutter(), selected_job.allowance, &BUDGET)
            .unwrap()
            .locate(&query)
            .unwrap()
    };
    let target_hit = locate(&target_bvh);
    let whole_hit = locate(&bvh);
    assert_eq!(part.face_of()[target_hit.triangle.unwrap() as usize], slope);
    assert_eq!(part.face_of()[whole_hit.triangle.unwrap() as usize], flat);
    assert!(neighbour_gouge(target_hit.tip).min_distance < -0.1);
    assert!(neighbour_gouge(whole_hit.tip).lower_bound >= -BUDGET.total());

    let resolved = resolve(&selected_job, &env).unwrap();
    for piece in &resolved.passes {
        for sample in &piece.samples {
            assert_eq!(sample.tag.source, [slope.0]);
            let contact = sample.contact.unwrap();
            assert!(contact.point.x >= 0.0);
            assert!(contact.normal.angle_to(&Unit3::Z) > 0.2);
        }
    }
    let spans = DirectRetractLinker
        .link(&resolved.passes, &selected_job, &mut env)
        .unwrap()
        .path;
    let mut cutting_length = 0.0;
    for span in spans {
        let Span::ConstantAxis { axis, moves } = span else {
            panic!("expected fixed-axis moves");
        };
        assert_eq!(axis, Unit3::Z);
        for motion in moves {
            let length = motion.curve.length();
            if motion.kind == MoveKind::Cut {
                cutting_length += length;
            }
            let samples = (length / 0.02).ceil().max(1.0) as u32;
            for i in 0..=samples {
                let tip = motion
                    .curve
                    .point_at(length * f64::from(i) / f64::from(samples));
                let margin = neighbour_gouge(tip).lower_bound;
                assert!(
                    margin >= -BUDGET.total(),
                    "raised shoulder gouge at {tip:?} during {:?}: {margin} mm",
                    motion.kind
                );
            }
        }
    }
    assert!(cutting_length > 1.0);

    let tip_path = guide(&[Point3::new(-2.5, 0.0, 2.0), Point3::new(2.5, 0.0, 2.0)]);
    let mut tip_job = op(&chart, &tip_path, &Fixed(Unit3::Z));
    tip_job.projection = Projection::CheckOnly;
    let resolved = resolve(&tip_job.with_selection(&selection).as_input(), &env).unwrap();
    assert!(
        resolved
            .passes
            .iter()
            .flat_map(|piece| &piece.samples)
            .all(|sample| {
                sample.contact.is_none()
                    && sample.tip.x >= -BUDGET.share(ToleranceStage::Tessellation)
            })
    );
}

#[test]
fn selection_splits_a_chord_crossing_a_notch_between_retained_poses() {
    let points = [
        [-2.0, -1.0],
        [2.0, -1.0],
        [2.0, 1.0],
        [0.035, 1.0],
        [0.035, -0.25],
        [-0.035, -0.25],
        [-0.035, 1.0],
        [-2.0, 1.0],
    ]
    .map(Point2::from_array);
    let contour = Contour2::new(
        (0..points.len())
            .map(|i| Seg2::Line {
                from: points[i],
                to: points[(i + 1) % points.len()],
            })
            .collect(),
        true,
        1e-8,
    )
    .unwrap();
    let region = Region2::from_contours(vec![contour.clone()], 1e-8).unwrap();
    let selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(contour),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        ..Selection::default()
    };
    let tips = [-1.5, -0.1, 0.1, 1.5].map(|x| Point3::new(x, 0.0, 0.0));
    let samples = tips
        .into_iter()
        .map(|tip| PoseSample {
            tip,
            axis: Unit3::Z,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(120.0),
            contact: None,
            tag: MoveTag::default(),
        })
        .collect();
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(17, 0.0),
        samples,
    }]);
    let part = box_mesh(Point3::splat(-52.0), Point3::splat(-51.0));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let assembly = ball();
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &assembly, &admissible);
    let chart = chart();
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));

    assert!(
        tips.iter()
            .all(|tip| region.signed_clearance(tip.truncate()) > 0.05)
    );
    assert!(region.signed_clearance(Point2::ZERO) < -0.03);
    let resolved = resolve(&job.with_selection(&selection).as_input(), &env).unwrap();
    assert_eq!(resolved.passes.len(), 2, "cutting chord crossed the notch");
    assert_eq!(resolved.trimmed.boundary, 1);
    let before = &resolved.passes[0];
    let after = &resolved.passes[1];
    assert_eq!(before.split_after, Some(SplitReason::OutsideContainment));
    assert_eq!(after.split_before, Some(SplitReason::OutsideContainment));
    assert_eq!(
        before
            .samples
            .iter()
            .map(|sample| sample.tip)
            .collect::<Vec<_>>(),
        tips[..2]
    );
    assert_eq!(
        after
            .samples
            .iter()
            .map(|sample| sample.tip)
            .collect::<Vec<_>>(),
        tips[2..]
    );
}

/// Resolution proves an operation had nothing to cut only where it measured
/// every sample of every pass outside the selection, by whichever limits
/// excluded them and in either pass order. A sample with no contact to
/// judge, or one the selection keeps that is then dropped as a sliver,
/// leaves the same refusal, with no witness, and without the proof.
#[test]
fn only_motion_measured_outside_the_selection_proves_nothing_to_cut() {
    use chipwise_camcore::pipeline::SelectionTrim;
    let part = flat_part();
    let (bvh, scene, assembly) = (Bvh::new(&part), scene(&part), ball());
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &assembly, &admissible);
    let chart = chart();
    // Slopes from 0.5 to 1 radian, touching 0.5 to 1 mm below the top.
    let selection = Selection {
        slope: Some((0.5, 1.0)),
        height: Some((-1.0, -0.5)),
        ..Selection::default()
    };
    let leaned = Unit3::new(Vec3::new(0.7_f64.sin(), 0.0, 0.7_f64.cos())).unwrap();
    let flat = Some((Unit3::Z, -0.75));
    let high = Some((leaned, -0.25));
    let kept = Some((leaned, -0.75));
    let line = |contacts: &[Option<(Unit3, f64)>]| {
        contacts
            .iter()
            .zip(-2..)
            .map(|(contact, x)| {
                let x = f64::from(x);
                PoseSample {
                    contact: contact.map(|(normal, z)| Contact {
                        point: Point3::new(x, 0.0, z),
                        normal,
                    }),
                    ..explicit(Point3::new(x, 0.0, 0.0))
                }
            })
            .collect::<Vec<_>>()
    };
    let resolved = |lines: &[Vec<PoseSample>]| {
        let pattern = Passes(
            lines
                .iter()
                .zip(0..)
                .map(|(samples, id)| Pass::Poses {
                    info: PassInfo::cut(id, 0.0),
                    samples: samples.clone(),
                })
                .collect(),
        );
        let job = op(&chart, &pattern, &Fixed(Unit3::Z));
        resolve(&job.with_selection(&selection).as_input(), &env)
    };
    let bare = |error: &PlanError| {
        (error.kind.clone(), error.stage, error.location)
            == (PlanErrorKind::MotionRemoved, Stage::Pattern, None)
    };
    assert_eq!(resolved(&[line(&[kept; 5])]).unwrap().passes.len(), 1);

    // Too shallow, and steep enough but too high: two limits, both measured.
    let shallow = line(&[flat; 5]);
    let raised = line(&[high; 5]);
    for lines in [
        [shallow.clone(), raised.clone()],
        [raised.clone(), shallow.clone()],
    ] {
        let error = resolved(&lines).unwrap_err();
        assert!(bare(&error), "{error}");
        assert_eq!(
            error.outside_selection,
            Some(SelectionTrim {
                slope: 5,
                height: 5,
                ..SelectionTrim::default()
            })
        );
    }
    let blind = line(&[flat, flat, None, flat, flat]);
    let sliver = line(&[flat, flat, kept, flat, flat]);
    for unproven in [blind, sliver] {
        for lines in [
            [shallow.clone(), unproven.clone()],
            [unproven.clone(), raised.clone()],
        ] {
            let error = resolved(&lines).unwrap_err();
            assert!(bare(&error), "{error}");
            assert_eq!(error.outside_selection, None);
        }
    }
}

#[test]
fn check_only_trims_by_tip_depth_even_when_both_original_vertices_are_outside() {
    let part = flat_part();
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let assembly = ball();
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &assembly, &admissible);
    let chart = chart();
    let pass = guide(&[Point3::new(-4.0, 0.0, 0.2), Point3::new(4.0, 0.0, 3.0)]);
    let mut job = op(&chart, &pass, &Fixed(Unit3::Z));
    job.projection = Projection::CheckOnly;
    let selection = Selection {
        height: Some((0.8, 2.0)),
        ..Selection::default()
    };
    let attached = job.with_selection(&selection);
    let resolved = resolve(&attached.as_input(), &env).unwrap();
    assert_eq!(resolved.passes.len(), 1);
    let pass = &resolved.passes[0];
    assert_eq!(pass.split_before, Some(SplitReason::HeightLimit));
    assert_eq!(pass.split_after, Some(SplitReason::HeightLimit));
    assert!(
        pass.samples
            .iter()
            .all(|sample| (0.8..=2.0).contains(&sample.tip.z))
    );
}

#[test]
fn oblique_contact_reaches_the_lower_rim_in_a_turned_chart_without_widening_a_fence() {
    use chipwise_camcore::pattern::{LineDirection, ParallelLines};
    // z = 3x/4. In chart coordinates the unit normal is (-.6, 0, .8).
    // A 2 mm bull with a .5 corner reaches the low edge with its axis
    // .5 + .5 * .6 = .8 mm beyond it, a ball at .6 and a flat at 1.
    let pattern = ParallelLines {
        angle: std::f64::consts::FRAC_PI_2,
        stepover: 0.1,
        direction: LineDirection::Zigzag,
        extend: 0.0,
    };
    let selection = Selection {
        target: Target::Faces(vec![FaceId(42)]),
        ..Default::default()
    };
    for (rotation, shape, expected, allowance) in [
        (
            DQuat::IDENTITY,
            CutterShape::Flat { diameter: 2.0 },
            1.0,
            0.0,
        ),
        (
            DQuat::from_rotation_x(1.3),
            CutterShape::Ball { diameter: 2.0 },
            0.6,
            0.0,
        ),
        (
            DQuat::from_rotation_y(-0.7),
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.5,
            },
            0.8,
            0.0,
        ),
        (
            DQuat::from_rotation_x(-0.4),
            CutterShape::Ball { diameter: 2.0 },
            0.72,
            0.2,
        ),
    ] {
        let shift = Vec3::new(11.0, -7.0, 9.0);
        let chart = PlaneChart::new(Rigid::from_rotation_translation(rotation, shift).unwrap());
        let axis = chart.lift(Point2::ZERO, 0.).unwrap().normal;
        let part = mesh(
            [(0., -2.), (4., -2.), (4., 2.), (0., 2.)]
                .map(|(x, y)| rotation * Vec3::new(x, y, 0.75 * x) + shift)
                .to_vec(),
            vec![[0, 1, 2], [0, 2, 3]],
        );
        let bvh = Bvh::new(&part);
        let scene = scene(&part);
        let cutter = assembly(shape);
        let fixed = Fixed(axis);
        let admissible = Admissible::Single(axis);
        let env = env(&bvh, &scene, &cutter, &admissible);
        let mut job = op(&chart, &pattern, &fixed);
        job.allowance = allowance;
        let limits = Region2::rectangle(Point2::new(0., -2.), Point2::new(4., 2.)).unwrap();
        for fenced in [false, true] {
            job.region = fenced.then_some(&limits);
            let selected = job.with_selection(&selection);
            let path = resolve(&selected.as_input(), &env).unwrap();
            let mut first = f64::INFINITY;
            let mut last = f64::NEG_INFINITY;
            let mut nearest = f64::INFINITY;
            for sample in path.passes.iter().flat_map(|p| &p.samples) {
                let contact = sample.contact.expect("selected slope contact");
                let [x, _, z] = (rotation.inverse() * (contact.point - shift)).to_array();
                assert!((z - 0.75 * x).abs() < BUDGET.total());
                nearest = nearest.min(x);
                let axis_x = (rotation.inverse() * (sample.tip - shift)).x;
                first = first.min(axis_x);
                last = last.max(axis_x);
            }
            assert!(
                (last - (4.0 - expected)).abs() < 0.11,
                "last axis {last}, expected offset {expected}"
            );
            if fenced {
                assert!(
                    first >= -BUDGET.total() && nearest > 0.5,
                    "{first} {nearest}"
                );
            } else {
                assert!(
                    first < -expected + 0.11,
                    "first axis {first}, expected offset {expected}"
                );
                assert!(nearest < 0.11, "first contact {nearest}");
            }
        }
    }
}

#[test]
fn a_shared_contact_preserves_short_rows_but_a_nearby_parallel_face_does_not() {
    use chipwise_camcore::pattern::{LineDirection, ParallelLines};
    let drive = FaceId(7);
    let other = FaceId(3);
    let selection = Selection {
        target: Target::Faces(vec![drive]),
        ..Default::default()
    };
    let raster = ParallelLines {
        angle: 0.0,
        stepover: 0.5,
        direction: LineDirection::Zigzag,
        extend: 0.0,
    };
    let run = |cover: bool, drive_first: bool| {
        // The 0.4 mm strip gets only one interior sample. Its neighbours
        // meet it at each endpoint. For the negative control another
        // face covers it, closer than the contact tolerance but distinct.
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut labels = Vec::new();
        let mut add = |id, left, right, z| {
            let i = vertices.len() as u32;
            vertices.extend([
                Point3::new(left, -1., z),
                Point3::new(right, -1., z),
                Point3::new(right, 1., z),
                Point3::new(left, 1., z),
            ]);
            triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
            labels.extend([id; 2]);
        };
        if drive_first {
            add(drive, -0.2, 0.2, 0.);
        }
        add(other, -2., -0.2, 0.);
        add(other, 0.2, 2., 0.);
        if cover {
            add(other, -1., 1., 1e-4);
        }
        if !drive_first {
            add(drive, -0.2, 0.2, 0.);
        }
        let part = TriMesh::new(
            vertices,
            triangles,
            labels,
            [drive, other]
                .map(|id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .to_vec(),
            MeshBuildOptions::default(),
        )
        .unwrap();
        let bvh = Bvh::new(&part);
        let scene = scene(&part);
        let cutter = assembly(CutterShape::Ball { diameter: 1. });
        let admissible = Admissible::Single(Unit3::Z);
        let env = env(&bvh, &scene, &cutter, &admissible);
        resolve(
            &op(&chart(), &raster, &Fixed(Unit3::Z))
                .with_selection(&selection)
                .as_input(),
            &env,
        )
    };
    for first in [false, true] {
        let result = run(false, first).unwrap();
        assert_eq!(result.passes.len(), 4);
        for row in result.passes {
            let a = row.samples.first().unwrap().tip;
            let b = row.samples.last().unwrap().tip;
            assert!((a.distance(b) - 0.4).abs() < 1e-8, "{a:?} {b:?}");
        }
        let refused = run(true, first).unwrap_err();
        assert_eq!(refused.kind, PlanErrorKind::MotionRemoved, "{refused}");
    }
}

#[test]
fn drive_surface_changes_contact_but_cannot_replace_the_physical_scene() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let selection = Selection {
        target: Target::Faces(vec![FaceId(42)]),
        ..Default::default()
    };
    let at = |z| box_mesh(Point3::new(-5., -4., -1.), Point3::new(5., 4., z));
    let over = at(0.45);
    let raised = Bvh::new(&over);
    let selected = job.with_selection(&selection).with_drive_surface(&raised);
    let result = resolve(&selected.as_input(), &env).unwrap();
    assert_eq!(result.passes.len(), 1);
    assert!(
        result.passes[0]
            .samples
            .iter()
            .all(|s| (s.tip.z - 0.45).abs() < 1e-7)
    );

    let inside = at(-0.25);
    let recessed = Bvh::new(&inside);
    let lower = job.with_selection(&selection).with_drive_surface(&recessed);
    let failure = resolve(&lower.as_input(), &env).unwrap_err();
    assert_eq!(failure.stage, Stage::Clearance);
    assert_eq!(failure.kind, PlanErrorKind::CollisionUnresolved);

    let original = resolve(&job, &env).unwrap();
    assert!(
        original.passes[0]
            .samples
            .iter()
            .all(|s| s.tip.z.abs() < 1e-7)
    );
}

#[test]
fn contact_track_cannot_jump_an_unselected_strip_or_a_real_slot() {
    for middle in [None, Some(FaceId(2)), Some(FaceId(1))] {
        let mut tri = vec![[0, 2, 3], [0, 3, 1], [4, 6, 7], [4, 7, 5]];
        let mut labels = vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)];
        if let Some(face) = middle {
            tri.extend([[2, 4, 5], [2, 5, 3]]);
            labels.extend([face; 2]);
        }
        let part = TriMesh::new(
            [-2., -0.001, 0.001, 2.]
                .into_iter()
                .flat_map(|x| [-1., 1.].map(|y| Point3::new(x, y, 0.)))
                .collect(),
            tri,
            labels,
            (0..3)
                .map(|i| FaceInfo {
                    id: FaceId(i),
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            MeshBuildOptions::default(),
        )
        .unwrap();
        let bvh = Bvh::new(&part);
        let scene = scene(&part);
        let ball = ball();
        let admissible = Admissible::Single(Unit3::Z);
        let env = env(&bvh, &scene, &ball, &admissible);
        let poses = Passes(vec![Pass::Poses {
            info: PassInfo::cut(17, 0.),
            samples: [-1., -0.1, 0.1, 1.]
                .into_iter()
                .map(|x| {
                    let tip = Point3::new(x, 0., 0.);
                    PoseSample {
                        contact: Some(Contact {
                            point: tip,
                            normal: Unit3::Z,
                        }),
                        ..explicit(tip)
                    }
                })
                .collect(),
        }]);
        let selection = Selection {
            target: Target::Faces(vec![FaceId(0), FaceId(1)]),
            ..Selection::default()
        };
        let result = resolve(
            &op(&chart(), &poses, &Fixed(Unit3::Z))
                .with_selection(&selection)
                .with_contact_domain(&chipwise_camcore::select::ContactDomain::MESH)
                .as_input(),
            &env,
        )
        .unwrap();
        assert_eq!(
            result.passes.len(),
            if middle == Some(FaceId(1)) { 1 } else { 2 },
            "{middle:?}"
        );
        if middle != Some(FaceId(1)) {
            let a = result.passes[0].samples.last().unwrap().tip;
            let b = result.passes[1].samples[0].tip;
            assert!(
                (a.x + 0.001).abs() < 1e-12 && (b.x - 0.001).abs() < 1e-12,
                "{a:?} {b:?}"
            );
            assert_eq!(
                result.trimmed.uncertain_tracks,
                usize::from(middle.is_none())
            );
        }
    }
}

#[test]
fn contact_track_clips_a_tilted_height_window_between_witnesses() {
    let part = box_mesh(Point3::new(-2., -2., -1.), Point3::new(2., 2., 0.));
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let ball = ball();
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &ball, &admissible);
    let frame = PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::from_rotation_y(30_f64.to_radians()), Point3::ZERO)
            .unwrap(),
    );
    let selection = Selection {
        height: Some((-0.012, 0.02)),
        ..Selection::default()
    };
    for sign in [1., -1.] {
        let poses = Passes(vec![Pass::Poses {
            info: PassInfo::cut(5, 0.),
            samples: [-1., 1.]
                .map(|x| {
                    let tip = Point3::new(sign * x, 0., 0.);
                    PoseSample {
                        contact: Some(Contact {
                            point: tip,
                            normal: Unit3::Z,
                        }),
                        ..explicit(tip)
                    }
                })
                .to_vec(),
        }]);
        let result = resolve(
            &op(&frame, &poses, &Fixed(Unit3::Z))
                .with_selection(&selection)
                .with_contact_domain(&chipwise_camcore::select::ContactDomain::MESH)
                .as_input(),
            &env,
        )
        .unwrap();
        assert_eq!(result.passes.len(), 1);
        let samples = &result.passes[0].samples;
        let mut expected = [-0.024, 0.04];
        if sign < 0. {
            expected.reverse();
        }
        assert!((samples[0].tip.x - expected[0]).abs() < 1e-12);
        assert!((samples.last().unwrap().tip.x - expected[1]).abs() < 1e-12);
    }
}

#[test]
fn explicit_surface_selection_requires_track_witnesses() {
    let part = flat_part();
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let ball = ball();
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &ball, &admissible);
    let samples = [-1., 1.]
        .map(|x| PoseSample {
            contact: None,
            ..explicit(Point3::new(x, 0., 0.))
        })
        .to_vec();
    let poses = Passes(vec![Pass::Poses {
        info: PassInfo::cut(17, 0.),
        samples,
    }]);
    let selection = Selection {
        target: Target::Faces(part.faces().iter().map(|info| info.id).collect()),
        ..Selection::default()
    };
    let failure = resolve(
        &op(&chart(), &poses, &Fixed(Unit3::Z))
            .with_selection(&selection)
            .with_contact_domain(&chipwise_camcore::select::ContactDomain::MESH)
            .as_input(),
        &env,
    )
    .unwrap_err();
    assert_eq!(failure.kind, PlanErrorKind::ToleranceNotAchievable);
    assert!(failure.outside_selection.is_none());
}
