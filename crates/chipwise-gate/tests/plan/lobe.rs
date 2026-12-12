use std::f64::consts::TAU;

use chipwise_camcheck::Case;
use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    chart::CylinderChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, SurfaceHint, TriMesh, Unit3,
    Vec3,
};
use chipwise_toolpath::Span;
use chipwise_tools::ToolKind;

use super::{cut_spans, operation, stock_entry, tool};

pub(super) const RADIUS: f64 = 9.0;
pub(super) const ECCENTRICITY: f64 = 2.0;
const CYLINDER_SEGMENTS: u32 = 192;
const RING_DEPTH: f64 = -2.4;

pub(super) fn radial(theta: f64) -> Vec3 {
    let (sin, cos) = theta.sin_cos();
    Vec3::new(0.0, cos, sin)
}

pub(super) fn part() -> Case {
    // S3's eccentric lobe has r(θ) = 2 cos θ + sqrt(81 - 4 sin² θ).
    // Build it as the equivalent circle centered 2 mm off the machine axis.
    let n = CYLINDER_SEGMENTS;
    let mut vertices = Vec::new();
    for x in [-1.2, 1.2] {
        for i in 0..n {
            let theta = TAU * f64::from(i) / f64::from(n);
            vertices.push(Vec3::new(x, ECCENTRICITY, 0.0) + RADIUS * radial(theta));
        }
    }
    let mut triangles = Vec::new();
    let mut face_ids = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[i, j, n + j], [i, n + j, n + i]]);
        face_ids.extend([FaceId(0); 2]);
    }
    for i in 1..n - 1 {
        triangles.extend([[0, i + 1, i], [n, n + i, n + i + 1]]);
        face_ids.extend([FaceId(1); 2]);
    }
    let part = TriMesh::new(
        vertices,
        triangles,
        face_ids,
        [0, 1]
            .map(|id| FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            })
            .to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(part.is_closed());
    let mut case = Case::from_mesh(
        "gate/lobe",
        "Eccentric S3 lobe",
        part,
        StockShape::Cylinder {
            start: [-1.2, 0.0, 0.0],
            end: [1.2, 0.0, 0.0],
            radius: 11.15,
        },
    );
    case.face_sets.insert("lobe".into(), [FaceId(0)].into());
    case.tools.push(tool(ToolKind::BallEndmill, 4.0, 5.0));
    case
}

struct Rings;

impl Pattern for Rings {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let period = ctx.chart.period().expect("lobe chart is periodic").y;
        Ok([-0.8, 0.0, 0.8]
            .into_iter()
            .enumerate()
            .map(|(id, x)| {
                Pass::chart_polyline(
                    PassInfo::cut(id as u32, RING_DEPTH),
                    Polyline2::new(vec![Point2::new(x, 0.0), Point2::new(x, period)]).unwrap(),
                )
            })
            .collect())
    }
}

pub(super) struct ProjectedNormal;

impl AxisPolicy for ProjectedNormal {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        // The analytic reference normal is independent of the locator. Add
        // axial lead to exercise the profile's great-circle projection.
        let ray = at.chart_normal.get();
        let radius =
            ECCENTRICITY * ray.y + (RADIUS.powi(2) - (ECCENTRICITY * ray.z).powi(2)).sqrt();
        let surface_normal = Unit3::new(radius * ray - ECCENTRICITY * Vec3::Y).unwrap();
        let lead = Unit3::new(surface_normal.get() + 0.12 * Vec3::X).unwrap();
        AxisRequest::new(lead, AxisFreedom::Flexible)
    }
}

#[test]
fn lobe_rings_follow_projected_normals() {
    let case = part();
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Y).unwrap();
    let op = operation(&case, "lobe-rings", &chart, &Rings, &ProjectedNormal);
    let report = GateRun::verify_twice(&Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        machine: "xyza-table",
        dialect: "iso-tcp",
        setup: Default::default(),
        assembly: None,
        target_faces: &["lobe".into()],
        spacing_mm: 0.22,
        link_options: stock_entry(),
    })
    .unwrap();
    let path = report.canonical.unwrap();
    let rings: Vec<_> = cut_spans(&path)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .collect();
    assert!(rings.len() >= 3);
    assert!(
        rings
            .iter()
            .flat_map(|samples| samples.iter())
            .all(|sample| sample.axis.get().x.abs() < 1e-8)
    );
    assert!(
        rings
            .iter()
            .flat_map(|samples| samples.iter())
            .any(|sample| {
                let radial = Unit3::new(Vec3::new(0.0, sample.tip.y, sample.tip.z)).unwrap();
                sample.axis.angle_to(&radial) > 5.0_f64.to_radians()
            })
    );
}
