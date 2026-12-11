use chipwise_cam::{analyse_step, freeform::FaceError};
use chipwise_geom::FaceId;

const SADDLE: &str = include_str!("../../../cam/fixtures/coupons/saddle.step");

#[test]
fn a_valid_surface_parameter_outside_the_face_trim_is_rejected() {
    // Extend the left control net to x = -10 mm without changing any
    // boundary edge. The surface is still z = 0.04*x*y, with the face
    // occupying only u in [0.5, 1] of the surface's [0, 1] knot span.
    const ORIGINAL: &str = "#5=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#2),(#3,#4))";
    const EXTENDED: &str = concat!(
        "#1001=CARTESIAN_POINT('',(-10.0,-5.0,2.0));\n",
        "#1002=CARTESIAN_POINT('',(-10.0,5.0,-2.0));\n",
        "#5=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1001,#1002),(#3,#4))"
    );
    assert!(SADDLE.contains(ORIGINAL));
    let step = SADDLE.replacen(ORIGINAL, EXTENDED, 1);
    let part = analyse_step(step.as_bytes()).unwrap();
    let face = part.freeform_face(FaceId(0)).unwrap();

    assert!(face.evaluate([0.75, 0.5]).is_ok());
    assert!(matches!(
        face.evaluate([0.25, 0.5]),
        Err(FaceError::OutsideTrim)
    ));

    let down = [0.0, 0.0, -1.0];
    assert!(face.project([-2.5, 0.0, 4.0], down, 10.0).is_ok());
    assert!(matches!(
        face.project([-7.5, 0.0, 4.0], down, 10.0),
        Err(FaceError::Miss)
    ));
}

#[test]
fn a_face_excluded_from_the_machined_part_is_unavailable() {
    let mut part = analyse_step(SADDLE.as_bytes()).unwrap();
    assert!(part.freeform_face(FaceId(0)).is_ok());

    part.analysis["machined_faces"] = serde_json::json!([1]);
    assert!(matches!(
        part.freeform_face(FaceId(0)),
        Err(FaceError::Unavailable)
    ));
    assert!(part.freeform_face(FaceId(1)).is_ok());
}
