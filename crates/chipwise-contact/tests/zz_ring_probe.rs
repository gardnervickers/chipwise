use chipwise_contact::{AdaptiveOptions, Guide, GuideAxes, GuideProjection, Locator};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, Polyline3, SurfaceHint, TriMesh, Unit3, Vec3, tolerance::ToleranceBudget};
use std::f64::consts::TAU;

fn cyl(r: f64, e: f64, n: u32) -> TriMesh {
    let mut v = Vec::new();
    for x in [-6.0, 6.0] { for i in 0..n { let t = TAU * f64::from(i) / f64::from(n); v.push(Vec3::new(x, e + r * t.cos(), r * t.sin())); } }
    let mut tri = Vec::new();
    for i in 0..n { let j = (i + 1) % n; tri.extend([[i, j, n + j], [i, n + j, n + i]]); }
    for i in 1..n - 1 { tri.extend([[0, i + 1, i], [n, n + i, n + i + 1]]); }
    let k = tri.len();
    TriMesh::new(v, tri, vec![FaceId(0); k], vec![FaceInfo { id: FaceId(0), hint: SurfaceHint::Freeform }], MeshBuildOptions::default()).unwrap()
}

#[test]
fn ring_probe() {
    for e in [0.0, 2.0] {
        let mesh = cyl(6.0, e, 192);
        let bvh = Bvh::new(&mesh);
        for shape in [CutterShape::Ball { diameter: 6.0 }, CutterShape::Flat { diameter: 6.0 }, CutterShape::Bull { diameter: 6.0, corner_radius: 1.0 }] {
            let cutter = Cutter::new(shape.clone(), 12.0).unwrap();
            let loc = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
            let m = 72;
            let pts: Vec<Vec3> = (0..=m).map(|i| { let t = TAU * f64::from(i) / f64::from(m); Vec3::new(0.0, 2.0 * t.cos(), 2.0 * t.sin()) }).collect();
            let axes: Vec<Unit3> = (0..=m).map(|i| { let t = TAU * f64::from(i) / f64::from(m); Unit3::new(Vec3::new(0.0, t.cos(), t.sin())).unwrap() }).collect();
            let path = Polyline3::new(pts).unwrap();
            let g = Guide { path: &path, axes: GuideAxes::PerVertex(&axes), projection: GuideProjection::ToolAxis, t_min: 0.0, t_max: 14.0 };
            let start = std::time::Instant::now();
            let p = loc.sample_guide(&g, &AdaptiveOptions::default(), &ToleranceBudget::finishing()).unwrap();
            eprintln!("e={e} {shape:?}: {} samples in {:?} {:?}", p.samples.len(), start.elapsed(), p.stats);
        }
    }
}
