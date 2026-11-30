use super::*;
use chipwise_camcore::{
    chart::{Chart as ChartMap, CylinderChart, StandardChart},
    pattern::ChartPath,
    pipeline::Projection,
    select::{Boundary, BoundaryGeometry, Selection, Target, ToolContainment},
};
use chipwise_geom::{Aabb2, Point2, plane2d::Region2};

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
            (ToolContainment::Inside, 1.75),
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
    let vertices = [-3.0, 0.0, 3.0]
        .into_iter()
        .flat_map(|x: f64| [-2.0, 2.0].map(move |y| Point3::new(x, y, x.max(0.0) * 0.5)))
        .collect();
    let flat = FaceId(1);
    let slope = FaceId(2);
    let part = TriMesh::new(
        vertices,
        vec![[0, 2, 3], [0, 3, 1], [2, 4, 5], [2, 5, 3]],
        vec![flat, flat, slope, slope],
        [flat, slope]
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
    let assembly = ball();
    let admissible = Admissible::Single(Unit3::Z);
    let env = env(&bvh, &scene, &assembly, &admissible);
    let chart = chart();
    let pass = guide(&[Point3::new(-2.5, 0.0, -1.0), Point3::new(2.5, 0.0, -1.0)]);
    let job = op(&chart, &pass, &Fixed(Unit3::Z));
    let selection = Selection {
        target: Target::Faces(vec![slope]),
        ..Selection::default()
    };
    let attached = job.with_selection(&selection);
    let resolved = resolve(&attached.as_input(), &env).unwrap();
    assert_eq!(
        resolved.passes[0].split_before,
        Some(SplitReason::OffTarget)
    );
    for piece in &resolved.passes {
        for sample in &piece.samples {
            assert_eq!(sample.tag.source, [slope.0]);
            let contact = sample.contact.unwrap();
            assert!(contact.point.x >= 0.0);
            assert!(contact.normal.angle_to(&Unit3::Z) > 0.2);
        }
        for pair in piece.samples.windows(2) {
            for i in 0..=20 {
                let tip = pair[0].tip.lerp(pair[1].tip, f64::from(i) / 20.0);
                let report = gouge(
                    &scene,
                    &assembly,
                    ToolPose {
                        tip,
                        axis: Unit3::Z,
                    },
                    1e-4,
                )
                .unwrap();
                assert!(report.depth <= BUDGET.total());
            }
        }
    }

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
