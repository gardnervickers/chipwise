mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::channel;
use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3};
use chipwise_ops_surface::{
    rest::{RestNote, RestNoteKind, RestSource},
    rest_rough::RestRough,
};

#[test]
fn roughing_levels_stop_at_the_allowance() {
    let part = channel(0.3).unwrap();
    let (passes, notes) = roughing_passes(&part);
    assert!(!passes.is_empty(), "{notes:?}");
    assert!(passes.iter().all(|pass| pass.info().depth >= 0.15));
    assert!(passes.iter().any(|pass| matches!(pass, Pass::Chart { .. })));
}

#[test]
fn an_open_part_section_uses_the_contact_footprint() {
    let part = channel(0.3).unwrap();
    let (closed_passes, _) = roughing_passes(&part);
    let mut levels: Vec<_> = closed_passes.iter().map(|pass| pass.info().depth).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    let seam_sample_z = levels.last().unwrap() + support::reference().tolerance_mm * 0.5;
    let mut vertices = part.vertices().to_vec();
    let seam = vertices.len() as u32;
    // This isolated open facet crosses one sample plane outside the stock.
    vertices.extend([
        Point3::new(20.0, 0.0, seam_sample_z - 0.1),
        Point3::new(20.0, 1.0, seam_sample_z + 0.1),
        Point3::new(20.0, -1.0, seam_sample_z + 0.1),
    ]);
    let mut triangles = part.triangles().to_vec();
    triangles.push([seam, seam + 1, seam + 2]);
    let seam_face = FaceId(100);
    let mut face_of = part.face_of().to_vec();
    face_of.push(seam_face);
    let mut faces = part.faces().to_vec();
    faces.push(FaceInfo {
        id: seam_face,
        hint: SurfaceHint::Freeform,
    });
    let open = TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    let section = Bvh::new(&open)
        .section_plane(Point3::new(0.0, 0.0, seam_sample_z), Unit3::Z, 0.015)
        .unwrap();
    assert!(section.iter().any(|path| !path.closed));

    let (passes, notes) = roughing_passes(&open);
    assert!(
        notes
            .iter()
            .all(|note| !matches!(note.kind, RestNoteKind::OpenPartSection { .. })),
        "{notes:?}"
    );
    for level in levels {
        assert!(
            passes
                .iter()
                .any(|pass| (pass.info().depth - level).abs() < 1e-9),
            "Cutting level near Z={level} is missing."
        );
    }
}

fn roughing_passes(part: &TriMesh) -> (Vec<Pass>, Vec<RestNote>) {
    let bvh = Bvh::new(part);
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.0 }, 4.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        depth: 0.15,
        ..support::context(&chart, &cutter)
    };
    let notes = Mutex::new(Vec::new());
    let pattern = RestRough {
        part: &bvh,
        settings: chipwise_ops_surface::rest::RestSettings {
            source: RestSource::InProcess,
            allowance_mm: 0.15,
            ..support::reference()
        },
        stepdown_mm: 0.5,
        stepover_mm: 0.2,
        cut_feed: 100.0,
        notes: &notes,
    };
    let passes = pattern.generate(&ctx).unwrap();
    (passes, notes.into_inner().unwrap())
}
