//! Independent checks against the two bilinear patches in make_saddle.py.
use chipwise::{
    Part,
    freeform::{FaceError, FaceId, Trim},
};

const SADDLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/saddle.step");
const DOWN: [f64; 3] = [0., 0., -1.];

fn close<const N: usize>(actual: [f64; N], expected: [f64; N]) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-8),
        "got {actual:?}, expected {expected:?}"
    );
}

#[test]
fn both_patches_follow_the_saddle_in_native_parameters() {
    let part = Part::from_step(SADDLE).unwrap();
    for (id, x_min) in [(FaceId(0), -5.), (FaceId(1), 0.)] {
        let face = part.freeform_face(id).unwrap();
        for [u, v] in [[0.13, 0.81], [0.5, 0.5], [0.91, 0.23]] {
            // z = xy/25. Each half spans 5 mm in u and 10 mm in v.
            let x: f64 = x_min + 5. * u;
            let y: f64 = -5. + 10. * v;
            let point = [x, y, x * y / 25.];
            let length = (x * x + y * y + 625.).sqrt();
            let normal = [-y / length, -x / length, 25. / length];
            let projected = face.project([x, y, 3.], DOWN, 5.).unwrap();
            for sample in [face.evaluate([u, v]).unwrap(), projected] {
                close(sample.uv, [u, v]);
                close(sample.point, point);
                close(sample.du, [5., 0., y / 5.]);
                close(sample.dv, [0., 10., x / 2.5]);
                close(sample.normal, normal);
                assert_eq!(sample.trim, Trim::Interior);
            }
        }
    }
}

#[test]
fn shared_edge_belongs_to_both_faces_and_outer_edges_include_the_corners() {
    let part = Part::from_step(SADDLE).unwrap();
    let left = part.freeform_face(FaceId(0)).unwrap();
    let right = part.freeform_face(FaceId(1)).unwrap();
    for v in [0., 0.25, 0.5, 0.875, 1.] {
        let y = 10. * v - 5.;
        let a = left.evaluate([1., v]).unwrap();
        let b = right.evaluate([0., v]).unwrap();
        close(a.normal, b.normal);
        for sample in [
            a,
            b,
            left.project([0., y, 2.], DOWN, 4.).unwrap(),
            right.project([0., y, 2.], DOWN, 4.).unwrap(),
        ] {
            close(sample.point, [0., y, 0.]);
            assert_eq!(sample.trim, Trim::Boundary);
        }
    }
    for uv in [[0., 0.5], [0.5, 0.], [0.5, 1.], [0., 1.]] {
        assert_eq!(left.evaluate(uv).unwrap().trim, Trim::Boundary);
    }
    assert_eq!(right.evaluate([1., 0.5]).unwrap().trim, Trim::Boundary);
}

#[test]
fn projection_follows_the_ray_and_stops_at_the_requested_distance() {
    let part = Part::from_step(SADDLE).unwrap();
    let face = part.freeform_face(FaceId(0)).unwrap();
    // At y = 2.5 the surface is the line z = x/10. The ray hits at t = 2.5.
    let origin = [-4., 2.5, 1.75];
    let direction = [0.6, 0., -0.8];
    let hit = face.project(origin, direction, 3.).unwrap();
    close(hit.point, [-2.5, 2.5, -0.25]);
    close(hit.uv, [0.5, 0.75]);
    assert!(matches!(
        face.project(origin, direction, 2.),
        Err(FaceError::Miss)
    ));
    // Only the other patch lies under this ray.
    assert!(matches!(
        face.project([2., 1., 3.], DOWN, 5.),
        Err(FaceError::Miss)
    ));
}

#[test]
fn invalid_input_and_outside_trim_are_distinct_from_unsupported_geometry() {
    let part = Part::from_step(SADDLE).unwrap();
    assert!(matches!(
        part.freeform_face(FaceId(99)),
        Err(FaceError::Unavailable)
    ));
    assert!(matches!(
        part.freeform_face(FaceId(2)),
        Err(FaceError::Unsupported)
    ));
    let face = part.freeform_face(FaceId(0)).unwrap();
    assert!(matches!(
        face.evaluate([-0.1, 0.5]),
        Err(FaceError::OutsideTrim)
    ));
    assert!(matches!(
        face.evaluate([f64::NAN, 0.5]),
        Err(FaceError::InvalidInput)
    ));
    let origin = [-2., 1., 3.];
    assert!(matches!(
        face.project(origin, [0.; 3], 5.),
        Err(FaceError::InvalidInput)
    ));
    assert!(matches!(
        face.project(origin, DOWN, -1.),
        Err(FaceError::InvalidInput)
    ));
}

#[test]
fn face_keys_track_source_bytes_and_face_index() {
    let original = Part::from_step(SADDLE).unwrap();
    let same = Part::from_step(SADDLE).unwrap();
    let renamed = std::str::from_utf8(SADDLE)
        .unwrap()
        .replace("FILE_NAME('saddle'", "FILE_NAME('renamed'");
    let changed = Part::from_step(renamed.as_bytes()).unwrap();
    let left = original.freeform_face(FaceId(0)).unwrap();
    assert_eq!(left.key(), same.freeform_face(FaceId(0)).unwrap().key());
    assert_ne!(left.key(), original.freeform_face(FaceId(1)).unwrap().key());
    assert_ne!(left.key(), changed.freeform_face(FaceId(0)).unwrap().key());
}

#[test]
fn a_ray_crossing_one_patch_twice_is_ambiguous() {
    // In the diagonal plane x=y, z=-0.2*x-0.16 intersects z=x²/25
    // at x=-4 and x=-1. A short ray reaches only the first crossing.
    let part = Part::from_step(SADDLE).unwrap();
    let face = part.freeform_face(FaceId(0)).unwrap();
    let origin = [-5., -5., 0.84];
    let dir = [1., 1., -0.2];
    close(
        face.project(origin, dir, 3.).unwrap().point,
        [-4., -4., 0.64],
    );
    assert!(matches!(
        face.project(origin, dir, 8.),
        Err(FaceError::Ambiguous)
    ));
}

#[test]
fn two_tessellations_sample_the_same_step_surface() {
    use haecceity::geom::{add, cross, dist, scale, sub, unit};
    let part = Part::from_step(SADDLE).unwrap();
    let brep = haecceity::read_step(SADDLE).unwrap();
    let mut previous = 0;
    for deflection in [0.04, 0.004] {
        let mut count = 0;
        let mut chord_error = 0.0_f64;
        let mut face_error = 0.0_f64;
        let mut normal_error = 0.0_f64;
        for i in 0..2 {
            let face = part.freeform_face(FaceId(i)).unwrap();
            let mesh = brep.triangulate(i as usize, deflection, 0.3).unwrap();
            assert!(mesh.converged);
            count += mesh.triangles.len();
            for tri in mesh.triangles {
                let [a, b, c] = tri.map(|j| mesh.points[j]);
                let p = scale(add(add(a, b), c), 1. / 3.);
                let [x, y, z] = p;
                let target = [x, y, x * y / 25.];
                let n = unit([-y, -x, 25.]).unwrap();
                let facet = unit(cross(sub(b, a), sub(c, a))).unwrap();
                let sample = face.project([x, y, 2.], DOWN, 4.).unwrap();
                chord_error = chord_error.max((z - target[2]).abs());
                normal_error = normal_error.max(dist(facet, n));
                face_error = face_error.max(dist(target, sample.point));
                close(sample.normal, n);
            }
        }
        eprintln!(
            "deflection={deflection} mm triangles={count} max_z_mm={chord_error} max_facet_normal_distance={normal_error} max_step_mm={face_error}"
        );
        assert!(count > previous);
        assert!(face_error < 1e-8 && face_error < chord_error);
        previous = count;
    }
}
