use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pipeline::CancellationToken,
    select::{Avoid, AvoidGeometry, Target},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{FaceInfo, MeshBuildOptions, Rigid, SurfaceHint, tolerance::ToleranceBudget};
use chipwise_toolpath::OpId;

use super::*;

// Face 8 from chipwise-geom/tests/fixtures/mesh/mold.json.gz. Compact the
// indices and preserve the fixture's coordinates and triangle winding.
const FLOOR_XY: [[f64; 2]; 36] = [
    [18.4251, -26.0],
    [18.4361, -26.1122],
    [19.0, -26.5749],
    [18.4688, -26.22],
    [18.522, -26.3194],
    [18.5935, -26.4065],
    [18.6806, -26.478],
    [18.78, -26.5312],
    [18.8878, -26.5639],
    [18.4251, -18.0],
    [41.0, -26.5749],
    [41.0, -17.4251],
    [41.1122, -26.5639],
    [41.22, -26.5312],
    [41.3194, -26.478],
    [41.4065, -26.4065],
    [41.478, -26.3194],
    [41.5312, -26.22],
    [41.5639, -26.1122],
    [41.5749, -26.0],
    [41.5749, -18.0],
    [41.5639, -17.8878],
    [41.22, -17.4688],
    [41.5312, -17.78],
    [41.478, -17.6806],
    [41.4065, -17.5935],
    [41.3194, -17.522],
    [41.1122, -17.4361],
    [19.0, -17.4251],
    [18.8878, -17.4361],
    [18.78, -17.4688],
    [18.6806, -17.522],
    [18.522, -17.6806],
    [18.5935, -17.5935],
    [18.4361, -17.8878],
    [18.4688, -17.78],
];
const FLOOR_TRIANGLES: [[u32; 3]; 34] = [
    [0, 1, 2],
    [1, 3, 2],
    [4, 2, 3],
    [4, 5, 2],
    [6, 2, 5],
    [6, 7, 2],
    [8, 2, 7],
    [0, 2, 9],
    [2, 10, 11],
    [12, 13, 10],
    [13, 14, 10],
    [14, 15, 10],
    [15, 16, 10],
    [16, 17, 10],
    [17, 18, 10],
    [18, 19, 10],
    [19, 20, 10],
    [10, 20, 11],
    [20, 21, 22],
    [23, 24, 21],
    [24, 25, 21],
    [25, 22, 21],
    [26, 22, 25],
    [22, 27, 20],
    [27, 11, 20],
    [11, 28, 2],
    [28, 9, 2],
    [28, 29, 9],
    [30, 31, 29],
    [29, 31, 32],
    [33, 32, 31],
    [29, 32, 34],
    [35, 34, 32],
    [34, 9, 29],
];
const FLOOR: FaceId = FaceId(8);

#[test]
fn scallop_front_stays_off_the_owned_flat_even_when_it_has_stock_left() {
    let other = FaceId(9);
    let mesh = TriMesh::new(
        vec![Point3::ZERO, Point3::X, Point3::Y, Point3::Z],
        vec![[0, 1, 2], [0, 2, 3]],
        vec![FLOOR, other],
        [FLOOR, other]
            .map(|id| FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            })
            .to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    let ctx = PatternCtx {
        op: &OpId("scallop on adjoining face".into()),
        chart: &PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap()),
        region: None,
        cutter: &Cutter::new(CutterShape::Ball { diameter: 0.5 }, 1.).unwrap(),
        tolerance: &ToleranceBudget::finishing(),
        stock: None,
        depth: 0.,
        cancellation: &CancellationToken::default(),
    };
    let selection = Selection {
        avoid: vec![Avoid {
            name: "finished flat".into(),
            geometry: AvoidGeometry::ProtectedFlat {
                faces: vec![FLOOR],
                axis: Unit3::Z,
                allowance_mm: 0.3,
            },
            clearance: 0.02,
        }],
        ..Selection::default()
    };
    let selected = selection::select(&mesh, &ctx, &selection).unwrap();
    assert_eq!(selected.face_of(), &[other]);
}

#[test]
fn mold_face_8_requires_working_mesh_refinement() {
    let floor = TriMesh::new(
        FLOOR_XY.map(|[x, y]| Point3::new(x, y, 23.0)).to_vec(),
        FLOOR_TRIANGLES.to_vec(),
        vec![FLOOR; FLOOR_TRIANGLES.len()],
        vec![FaceInfo {
            id: FLOOR,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();

    // Every original vertex lies on the source boundary. An unrefined
    // boundary march is identically zero on the actual 211.5 mm² floor.
    let source_vertices: std::collections::BTreeSet<_> =
        floor.boundary_edges().into_iter().flatten().collect();
    assert_eq!(source_vertices.len(), floor.vertices().len());

    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let ctx = PatternCtx {
        op: &OpId("mold-face-8-scallop".into()),
        chart: &chart,
        region: None,
        cutter: &Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap(),
        tolerance: &ToleranceBudget::finishing(),
        stock: None,
        depth: 23.0,
        cancellation: &CancellationToken::default(),
    };
    let selection = Selection {
        target: Target::Faces(vec![FLOOR]),
        ..Selection::default()
    };
    let scallop = Scallop::new(&floor, 0.01);
    let error = scallop
        .plan_guides(&ctx, &selection, None, false)
        .unwrap_err();
    assert!(error.contains("only 0.0%"), "{error}");
    let raw = scallop.diagnostics().unwrap();
    let passes = scallop.generate_selected(&ctx, &selection, None).unwrap();
    let refined = scallop.diagnostics().unwrap();

    eprintln!(
        "Mold face 8 coverage {:.1}% with {} triangles, {:.1}% with {} refined triangles",
        100.0 * raw.face_coverage[&FLOOR],
        raw.triangles,
        100.0 * refined.face_coverage[&FLOOR],
        refined.triangles,
    );
    assert_eq!(raw.face_coverage[&FLOOR], 0.0);
    assert!(refined.face_coverage[&FLOOR] >= 0.95);
    assert!(!passes.is_empty());
}

#[test]
fn point_source_connects_nested_levels_as_one_guide() {
    let sides = 64;
    let mut points = vec![Point3::ZERO];
    points.extend((0..sides).map(|i| {
        let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(sides)).sin_cos();
        Point3::new(2.0 * cos, 2.0 * sin, 0.0)
    }));
    let triangles = (0..sides)
        .map(|i| [0, i + 1, (i + 1) % sides + 1])
        .collect();
    let mesh = TriMesh::new(
        points,
        triangles,
        vec![FaceId(0); sides as usize],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Plane {
                normal: Unit3::Z,
                offset_mm: 0.0,
            },
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let ctx = PatternCtx {
        op: &OpId("scallop-point-source".into()),
        chart: &chart,
        region: None,
        cutter: &Cutter::new(CutterShape::Ball { diameter: 1.0 }, 3.0).unwrap(),
        tolerance: &ToleranceBudget::finishing(),
        stock: None,
        depth: 0.0,
        cancellation: &CancellationToken::default(),
    };
    let mut separate = Scallop::new(&mesh, 0.04);
    separate.source = Source::InsideOut(vec![Point3::ZERO]);
    let passes = separate.generate(&ctx).unwrap();
    assert_eq!(passes.len(), 5);
    let connected = separate.with_spiral(true);
    let mut passes = connected.generate(&ctx).unwrap();
    assert_eq!(passes.len(), 1);
    let Pass::Guide { path, .. } = passes.pop().unwrap() else {
        panic!("expected the spiral to be a surface guide");
    };
    let points = path.points();
    assert!(points[0].truncate().length() < 0.25);
    assert!(points.last().unwrap().truncate().length() > 1.75);
}

#[test]
fn smoothed_straight_contact_guide_compensates_a_tilted_ball_nose() {
    let mesh = TriMesh::new(
        vec![
            Point3::new(-1.0, -1.0, 0.0),
            Point3::new(2.0, -1.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ],
        vec![[0, 1, 2]],
        vec![FaceId(0)],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Plane {
                normal: Unit3::Z,
                offset_mm: 0.0,
            },
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let radius = 2.0;
    let (sin, cos) = 20.0_f64.to_radians().sin_cos();
    let policy = Fixed(Unit3::new(Point3::new(sin, 0.0, cos)).unwrap());
    let cutter = Cutter::new(
        CutterShape::Ball {
            diameter: 2.0 * radius,
        },
        8.0,
    )
    .unwrap();
    let tolerance = ToleranceBudget::finishing();
    let ctx = PatternCtx {
        op: &OpId("scallop-smoothed-straight".into()),
        chart: &chart,
        region: None,
        cutter: &cutter,
        tolerance: &tolerance,
        stock: None,
        depth: 0.0,
        cancellation: &CancellationToken::default(),
    };
    let pattern = Scallop::new(&mesh, 0.04)
        .with_cusp_metric(&policy, None)
        .with_smoothed_contact_guides();
    let guide = pattern
        .prepare_guide(
            &ctx,
            &Bvh::new(&mesh),
            &Surface::new(&mesh),
            vec![Point3::ZERO, 0.5 * Point3::Y, Point3::Y],
            Nose::new(&cutter),
            PassInfo::cut(0, 0.0),
        )
        .unwrap();

    let floor = radius * (1.0 - cos) - 2.0 * tolerance.share(ToleranceStage::Contact);
    for point in guide.points() {
        assert!((point.x + radius * sin).abs() < 1.0e-12, "{point:?}");
        assert!((point.z - floor).abs() < 1.0e-12, "{point:?}");
    }
    assert_eq!(guide.points()[0].y, 0.0);
    assert_eq!(guide.points().last().unwrap().y, 1.0);
}

/// A closed level around a 20 by 8 pocket starts midway along a long wall,
/// not at the corner where the march happened to meet it.
#[test]
fn closed_guide_starts_midway_along_its_longest_straight() {
    let mut points: Vec<Point3> = [
        [0.0, 0.0],
        [5.0, 0.0],
        [10.0, 0.0],
        [15.0, 0.0],
        [20.0, 0.0],
        [20.0, 4.0],
        [20.0, 8.0],
        [10.0, 8.0],
        [0.0, 8.0],
        [0.0, 4.0],
        [0.0, 0.0],
    ]
    .map(|[x, y]| Point3::new(x, y, 1.0))
    .to_vec();
    let mut guide = levels::Guide {
        level: 0,
        component: 0,
        points: points.clone(),
        closed: true,
    };
    start_on_a_straight(&mut guide);
    // Either long wall; both are 20 mm.
    assert_eq!(guide.points[0].x, 10.0);
    assert_eq!(guide.points.first(), guide.points.last());
    assert_eq!(guide.points.len(), points.len());
    // An open guide keeps its ends.
    points.pop();
    let mut open = levels::Guide {
        level: 0,
        component: 0,
        points: points.clone(),
        closed: false,
    };
    start_on_a_straight(&mut open);
    assert_eq!(open.points, points);
}

#[test]
fn a_collapsed_peak_does_not_send_a_singleton_to_axis_policy() {
    let ring = |size: f64| {
        let points = vec![
            Point3::ZERO,
            size * Point3::X,
            size * Point3::Y,
            Point3::ZERO,
        ];
        cutting_pass(PassInfo::cut(0, 0.0), finish_guide(points, 0.001).unwrap())
    };
    assert!(ring(0.0005).is_none());
    let Some(Pass::Guide { path, .. }) = ring(0.1) else {
        panic!("a neighbouring ring with usable tangents must survive");
    };
    assert_eq!(path.points().len(), 4);
    assert!(path.tangent_at(0.0).is_ok());
}
