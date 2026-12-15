use super::*;
use chipwise_camcore::{
    chart::{Chart as ChartMap, CylinderChart, StandardChart},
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
