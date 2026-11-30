use chipwise_contact::{ContactError, ContactFeature, LocateGrid, LocateQuery, Locator, ToolPose};
use chipwise_cutter::{Cutter, CutterShape, SegmentRole};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, PointIn, SurfaceHint, TriMesh, Unit3, Vec3, VecIn,
    glam::DQuat, tolerance::ToleranceBudget,
};

fn mesh(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn pose_maps_tip_and_axis_and_stabilizes_near_both_poles() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<ContactError>();
    send_sync::<Locator<'_>>();
    for axis in [
        Unit3::Z,
        Unit3::NEG_Z,
        Unit3::X,
        Unit3::new(Vec3::new(1e-18, -1e-19, -1.0)).unwrap(),
        Unit3::new(Vec3::new(1e-18, -1e-19, 1.0)).unwrap(),
        Unit3::new(Vec3::new(1.0, 2.0, -3.0)).unwrap(),
    ] {
        let tip = Vec3::new(42.0, -13.0, 17.0);
        let pose = ToolPose { tip, axis };
        let frame = pose.to_tool_frame().unwrap();
        assert_eq!(
            frame.apply_point(PointIn::new(tip)).into_inner(),
            Vec3::ZERO
        );
        assert!((frame.apply_vec(VecIn::new(axis.get())).into_inner() - Vec3::Z).length() < 2e-15);
    }
    assert!(matches!(
        ToolPose {
            tip: Vec3::NAN,
            axis: Unit3::X
        }
        .to_tool_frame(),
        Err(ContactError::NonFinite { .. })
    ));
}

#[test]
fn rejected_inputs_and_empty_mesh() {
    let empty = mesh(vec![], vec![]);
    let bvh = Bvh::new(&empty);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap();
    let budget = ToleranceBudget::finishing();
    assert!(matches!(
        Locator::new(&bvh, &cutter, -1.0, &budget),
        Err(ContactError::InvalidAllowance(_))
    ));
    for allowance in [f64::NAN, f64::INFINITY] {
        assert!(matches!(
            Locator::new(&bvh, &cutter, allowance, &budget),
            Err(ContactError::NonFinite { .. })
        ));
    }
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let guide = Vec3::new(0.0, 0.0, 1.0);
    let mut query = LocateQuery::axial(guide, Unit3::Z, -4.0, 3.0);
    let miss = locator.locate(&query).unwrap();
    assert!(!miss.touched);
    assert_eq!(
        (miss.t, miss.tip, miss.cc_point),
        (-4.0, -3.0 * Vec3::Z, -3.0 * Vec3::Z)
    );
    query.t_max = -5.0;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::InvalidInterval { .. })
    ));
    query.t_max = f64::INFINITY;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::NonFinite { .. })
    ));
    query.t_max = 3.0;
    query.direction = Unit3::X;
    let miss = locator.locate(&query).unwrap();
    assert!(!miss.touched);
    assert_eq!(miss.tip, guide - 4.0 * Vec3::X);
    query.guide = Vec3::NAN;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::NonFinite { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::ZERO, Vec3::Z, 0.0, 1.0),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::Z, Vec3::ZERO, 0.0, 1.0),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::Z, Vec3::splat(f64::INFINITY), 0.0, 1.0),
        Err(ContactError::NonFinite { .. })
    ));

    let mut grid = LocateGrid {
        origin: guide,
        axis: Unit3::Z,
        x_dir: Unit3::X,
        nx: usize::MAX,
        ny: 2,
        step: 1.0,
        t_min: 0.0,
        t_max: 10.0,
    };
    assert!(matches!(
        locator.locate_grid(&grid),
        Err(ContactError::InvalidGrid { .. })
    ));
    grid.nx = 0;
    assert!(locator.locate_grid(&grid).unwrap().is_empty());
    grid.x_dir = Unit3::Z;
    assert!(matches!(
        locator.locate_grid(&grid),
        Err(ContactError::InvalidGrid { .. })
    ));
}

#[test]
fn finite_interval_distinguishes_above_tool_collision_grazing_and_contact() {
    let floor = || {
        vec![
            Vec3::new(-2.0, -2.0, 0.0),
            Vec3::new(2.0, -2.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        ]
    };
    let mut points = floor();
    points.extend(floor().into_iter().map(|p| p + 7.0 * Vec3::Z));
    let mesh = mesh(points, vec![[0, 1, 2], [3, 4, 5]]);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 2.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let at = |lo, hi| locator.locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, lo, hi));
    let first = at(-2.0, 6.0);
    assert!(matches!(
        first,
        Err(ContactError::StartInCollision { triangle: 1, .. })
    ));
    let cap = at(-2.0, 5.0).unwrap();
    assert_eq!(
        (cap.t, cap.band_index, cap.role),
        (5.0, None, SegmentRole::NonCutting)
    );
    assert_eq!(at(-2.0, 4.0).unwrap().t, 0.0); // Upper triangle clears above the tool.
    assert_eq!(at(0.0, 0.0).unwrap().t, 0.0);
    assert!(at(0.0, 0.0).unwrap().touched);
    assert!(matches!(
        at(-4.0, -1.0),
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
    assert!(!at(-4.0, -3.0).unwrap().touched);
    let away = locator
        .locate(&LocateQuery::axial(Vec3::X * 100.0, Unit3::Z, -4.0, 4.0))
        .unwrap();
    assert!(!away.touched);
}

#[test]
fn tangent_vertical_facet_band_boundary_and_degenerate_triangles() {
    let mesh = mesh(
        vec![
            Vec3::new(1.0, -2.0, 0.0),
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(1.0, 0.0, 3.0),
            Vec3::new(-1.0, 0.0, 5.0),
        ],
        vec![[0, 1, 2], [3, 3, 3]],
    );
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 3.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let at = |lo, hi| {
        locator
            .locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, lo, hi))
            .unwrap()
    };
    let vertex = at(-2.0, 10.0);
    assert_eq!(
        (vertex.t, vertex.triangle, vertex.feature),
        (4.0, Some(1), ContactFeature::Vertex(3))
    );
    assert!(vertex.cc_normal.is_none());
    let side = at(-2.0, 1.0);
    assert_eq!((side.t, side.triangle), (1.0, Some(0)));
    assert!((side.cc_point.x - 1.0).abs() < 1e-12 && side.cc_point.y.abs() < 1e-12);
}

#[test]
fn a_radial_shoulder_has_a_solid_core_at_the_band_join() {
    let mesh = mesh(
        vec![
            Vec3::new(0.2, -0.1, 2.0),
            Vec3::new(0.2, 0.1, 2.0),
            Vec3::new(0.3, 0.0, 2.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::TSlot {
            diameter: 4.0,
            width: 2.0,
            neck_diameter: 2.0,
        },
        4.0,
    )
    .unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let query = LocateQuery::axial(Vec3::ZERO, Unit3::Z, -4.0, 0.0);
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
}

#[test]
fn horizontal_facet_witness_rotates_about_the_tool_axis() {
    let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
    let triangle = [
        Vec3::new(-4.0, -4.0, 0.0),
        Vec3::new(4.0, -4.0, 0.0),
        Vec3::new(0.0, 5.0, 0.0),
    ];
    let contact = |rotation: DQuat| {
        let mesh = mesh(triangle.map(|p| rotation * p).to_vec(), vec![[0, 1, 2]]);
        let bvh = Bvh::new(&mesh);
        let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
        locator
            .locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, -1.0, 4.0))
            .unwrap()
    };
    let reference = contact(DQuat::IDENTITY);
    let rotation = DQuat::from_rotation_z(1.9);
    let rotated = contact(rotation);
    assert_eq!(
        (reference.feature, rotated.feature),
        (ContactFeature::Facet, ContactFeature::Facet)
    );
    assert!((rotation * reference.cc_point - rotated.cc_point).length() < 1e-12);
}
