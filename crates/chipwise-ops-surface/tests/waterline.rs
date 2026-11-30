use chipwise_camcore::{
    chart::PlaneChart,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::CancellationToken,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, Rigid, SurfaceHint, TriMesh, Unit3,
    tolerance::ToleranceBudget,
};
use chipwise_ops_surface::waterline::Waterline;
use chipwise_toolpath::OpId;

#[test]
fn analytic_plane_sets_the_flat_height() {
    let sampled = 0.7316;
    let exact = 0.732;
    let face = FaceId(1);
    let mesh = TriMesh::new(
        vec![
            Point3::new(0.0, 0.0, sampled),
            Point3::new(1.0, 0.0, sampled),
            Point3::new(1.0, 1.0, sampled),
            Point3::new(0.0, 1.0, sampled),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
        vec![face; 2],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Plane {
                normal: Unit3::Z,
                offset_mm: exact,
            },
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&mesh);
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let pattern = Waterline {
        part: &bvh,
        allowance: 0.0,
        stepdown: 0.2,
        detect_flats: true,
        flat_angle_tolerance: 0.01,
        stepover: 0.25,
        max_scallop: None,
        slope: None,
    };
    let rows = pattern
        .fixed(Unit3::Z, 150.0)
        .generate(&PatternCtx {
            op: &OpId("plane-hint".into()),
            chart: &chart,
            region: None,
            cutter: &Cutter::new(CutterShape::Flat { diameter: 0.5 }, 1.0).unwrap(),
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &CancellationToken::default(),
        })
        .unwrap();
    assert!(!rows.is_empty());
    for pass in rows {
        let Pass::Poses { info, samples } = pass else {
            panic!("expected a fixed waterline pose pass")
        };
        assert!((info.depth - exact).abs() <= 1e-12);
        assert!(
            samples
                .iter()
                .all(|sample| (sample.tip.z - exact).abs() <= 1e-12)
        );
    }
}
