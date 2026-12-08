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
use chipwise_stockview::DexelStock;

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

/// A level at a height that earlier cutting already reached roughs only what
/// still stands there. A window is cut across the middle of the channel down
/// to the first level's height; that level then leaves the window alone,
/// wherever the height falls between the stock model's rays (#139).
#[test]
fn a_level_skips_what_an_earlier_cut_already_took_to_its_height() {
    let part = channel(0.3).unwrap();
    let prior = support::prior_ball();
    // The cuts at one level that cross the middle of the channel, X0.
    let crossing = |passes: &[Pass], level: f64| {
        let cuts: Vec<_> = passes
            .iter()
            .filter(|pass| pass.info().depth == level)
            .flat_map(|pass| match pass {
                Pass::Chart { path, .. } => path.segments.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(!cuts.is_empty(), "no cuts at Z{level}");
        cuts.iter()
            .filter(|segment| segment.from().x.min(segment.to().x) < 0.0)
            .filter(|segment| segment.from().x.max(segment.to().x) > 0.0)
            .count()
    };
    // A sixth of the ray spacing apart, so the first levels sit at every
    // position between two rays.
    for stepdown in (0..6).map(|step| 0.5 + 0.016 * f64::from(step)) {
        // The highest level, at the height the planner works out. The ball
        // left stock in both corners for the length of the channel.
        let (passes, _) = rough(&part, &prior, 0.15, stepdown);
        let level = passes
            .iter()
            .map(|pass| pass.info().depth)
            .reduce(f64::max)
            .unwrap();
        assert!(crossing(&passes, level) > 0, "stepdown {stepdown}");
        // With the stock above that height cut away from X-1 to X1, the
        // corners on either side remain and nothing crosses between them.
        let cut = support::cut_window_above(&prior, level);
        let (passes, _) = rough(&part, &cut, 0.15, stepdown);
        assert_eq!(
            crossing(&passes, level),
            0,
            "stepdown {stepdown}: the level at Z{level} cuts across the window"
        );
    }
}

fn roughing_passes(part: &TriMesh) -> (Vec<Pass>, Vec<RestNote>) {
    rough(part, &support::prior_ball(), 0.15, 0.5)
}

/// Rest roughing of the stock down to `depth`, with a 1 mm flat cutter.
fn rough(
    part: &TriMesh,
    stock: &DexelStock,
    depth: f64,
    stepdown_mm: f64,
) -> (Vec<Pass>, Vec<RestNote>) {
    let bvh = Bvh::new(part);
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.0 }, 4.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(stock),
        depth,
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
        stepdown_mm,
        stepover_mm: 0.2,
        cut_feed: 100.0,
        notes: &notes,
    };
    let passes = pattern.generate(&ctx).unwrap();
    (passes, notes.into_inner().unwrap())
}
