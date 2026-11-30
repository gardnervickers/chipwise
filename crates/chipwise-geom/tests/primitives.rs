use chipwise_geom::glam::{DQuat, EulerRot};
use chipwise_geom::{
    Aabb2, Aabb3, Chart, Frame, GeomError, Part, Point2, Point3, PointIn, Rigid, Tool, Unit2,
    Unit3, UnitIn, Vec2, Vec3, VecIn, Work,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use serde::{Serialize, de::DeserializeOwned};
use std::fmt::Debug;

fn round_trip<T: Serialize + DeserializeOwned + Debug + PartialEq>(value: T) {
    let json = serde_json::to_string(&value).unwrap();
    assert_eq!(serde_json::from_str::<T>(&json).unwrap(), value);
}

fn assert_rigid_json_stable<F: Frame, T: Frame>(value: Rigid<F, T>) {
    let original = serde_json::to_string(&value).unwrap();
    let decoded: Rigid<F, T> = serde_json::from_str(&original).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), original);
}

#[test]
fn unit_directions_validate_without_renormalizing_decoded_values() {
    for vector in [Vec3::ZERO, Vec3::NAN, Vec3::INFINITY, Vec3::X * 0.5] {
        assert!(Unit3::from_unit(vector).is_none());
    }
    for vector in [
        Vec3::ZERO,
        Vec3::NAN,
        Vec3::X * 1e-13,
        Vec3::splat(f64::MIN_POSITIVE),
    ] {
        assert!(Unit3::new(vector).is_none());
    }
    assert_eq!(Unit3::new(Vec3::X * 1e-12), Some(Unit3::X));
    assert_eq!(Unit3::new(Vec3::X * f64::MAX), Some(Unit3::X));
    for json in ["[0,0,0]", "[1,0,1]", "[null,0,1]", "[1e400,0,1]"] {
        assert!(serde_json::from_str::<Unit3>(json).is_err());
    }
    assert!(serde_json::from_str::<Unit2>("[2,0]").is_err());
    let almost_unit = Vec3::Z * (1.0 + 0.5e-9);
    let unit: Unit3 = serde_json::from_str("[0,0,1.0000000005]").unwrap();
    assert_eq!(unit.get(), almost_unit);
    round_trip(unit);
    round_trip(Unit2::new(Vec2::new(1.0, 2.0)).unwrap());
    assert_eq!(Unit2::X.perp(), Unit2::Y);
    let normal = Unit3::new(Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let (a, b) = normal.any_orthonormal_pair();
    assert!(a.get().cross(b.get()).distance(normal.get()) < 1e-14);
    assert!(a.get().dot(normal.get()).abs() < 1e-14);
    assert_eq!(normal.any_orthonormal_pair(), (a, b));
    assert_eq!(Unit3::Z.angle_to(&Unit3::NEG_Z), std::f64::consts::PI);
}

#[test]
fn rigid_json_has_no_frame_markers_and_validates() {
    let rigid =
        Rigid::<Part, Work>::from_rotation_translation(DQuat::IDENTITY, Vec3::new(1.0, 2.0, 3.0))
            .unwrap();
    assert_eq!(
        serde_json::to_string(&rigid).unwrap(),
        r#"{"rotation":[0.0,0.0,0.0,1.0],"translation":[1.0,2.0,3.0]}"#
    );
    round_trip(rigid);
    let matrix = rigid.to_matrix();
    let point = Point3::new(4.0, 5.0, 6.0);
    assert_eq!(
        matrix.transform_point3(point),
        rigid.apply_point(PointIn::new(point)).into_inner()
    );
    assert!(
        serde_json::from_str::<Rigid<Part, Work>>(
            r#"{"rotation":[0.0,0.0,0.0,2.0],"translation":[1.0,2.0,3.0]}"#
        )
        .is_err()
    );
    assert!(matches!(
        Rigid::<Part, Work>::from_rotation_translation(DQuat::IDENTITY, Vec3::NAN),
        Err(GeomError::NonFinite { .. })
    ));
    assert!(matches!(
        Rigid::<Part, Work>::from_axes(Point3::ZERO, Unit3::X, Unit3::NEG_X, 1.0),
        Err(GeomError::Parallel { .. })
    ));
    assert!(matches!(
        Rigid::<Part, Work>::from_axes(
            Point3::ZERO,
            Unit3::X,
            Unit3::new(Vec3::new(1.0, 1.0, 0.0)).unwrap(),
            0.01,
        ),
        Err(GeomError::OutOfRange { .. })
    ));
    round_trip(Part);
    round_trip(Work);
    round_trip(Chart);
    round_trip(Tool);
    round_trip(PointIn::<Part>::new(Point3::splat(3.0)));
    round_trip(VecIn::<Tool>::new(Vec3::Y));
    round_trip(UnitIn::<Chart>::new(Unit3::Z));
    assert_eq!(
        [Part::NAME, Work::NAME, Tool::NAME, Chart::NAME],
        ["part", "work", "tool", "chart"]
    );
}

#[test]
fn rigid_normalizes_only_outside_the_rotation_roundoff_guard() {
    let almost_unit = DQuat::IDENTITY * (1.0 + f64::EPSILON);
    let rigid = Rigid::<Part, Part>::from_rotation_translation(almost_unit, Vec3::ZERO).unwrap();
    assert_eq!(
        serde_json::to_value(rigid).unwrap()["rotation"],
        serde_json::to_value(almost_unit).unwrap()
    );

    let json = r#"{"rotation":[0.0,0.0,0.0,1.0000000005],"translation":[0.0,0.0,0.0]}"#;
    let normalized = serde_json::from_str::<Rigid<Part, Part>>(json).unwrap();
    assert_eq!(normalized, Rigid::identity());
    assert_rigid_json_stable(normalized);
    assert_rigid_json_stable(normalized.inverse());
}

#[test]
fn bounds_handle_empty_boxes_and_inclusive_faces() {
    let a = Aabb3::from_points([Point3::ZERO, Point3::splat(2.0)]);
    let b = Aabb3::from_points([Point3::splat(2.0), Point3::splat(5.0)]);
    assert_eq!(a.center(), Point3::ONE);
    assert_eq!(a.extent(), Vec3::splat(2.0));
    assert!(a.contains_point(b.min));
    assert!(a.intersects(&b));
    assert!(!a.intersects(&Aabb3::empty()));
    assert_eq!(a.union(&b).max, b.max);
    assert_eq!(a.expanded(0.5).min, a.min - Vec3::splat(0.5));
    assert!(a.expanded(-1.5).is_empty());
    assert_eq!(Aabb3::empty().union(&a), a);
    round_trip(a);
    round_trip(Aabb3::empty());
    let points = [Point2::new(-3.0, 1.0), Point2::new(1.0, 6.0)];
    let mut flat = Aabb2::from_points(points.iter());
    flat.include_point(Point2::new(3.0, 2.0));
    assert_eq!(flat.max, Point2::new(3.0, 6.0));
    assert_eq!(flat.extent(), Vec2::new(6.0, 5.0));
    round_trip(flat);
    round_trip(Aabb2::empty());
    round_trip(Point2::X);
    round_trip(Vec2::Y);
    round_trip(Point3::Z);
    round_trip(Vec3::X);
}

#[test]
fn geometry_errors_serialize_and_report_units() {
    let error = GeomError::OffPlane {
        what: "arc end point",
        distance_mm: 0.02,
    };
    assert_eq!(error.to_string(), "arc end point is 0.02 mm off its plane");
    assert_eq!(
        serde_json::to_value(error).unwrap(),
        serde_json::json!({"OffPlane": {"what": "arc end point", "distance_mm": 0.02}})
    );
}

fn vector() -> impl Strategy<Value = Vec3> {
    prop::array::uniform3(-100.0..100.0).prop_map(Vec3::from_array)
}

fn rotation() -> impl Strategy<Value = DQuat> {
    prop::array::uniform3(-3.0..3.0).prop_map(|[x, y, z]| DQuat::from_euler(EulerRot::XYZ, x, y, z))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: RngSeed::Fixed(0x01a),
        .. ProptestConfig::default()
    })]

    #[test]
    fn rigid_json_is_byte_stable_for_constructed_and_derived_transforms(
        first in (rotation(), vector()),
        second in (rotation(), vector()),
        scale_error in -0.9e-9..0.9e-9f64,
    ) {
        let a = Rigid::<Part, Work>::from_rotation_translation(first.0, first.1).unwrap();
        let b = Rigid::<Work, Tool>::from_rotation_translation(second.0 * (1.0 + scale_error), second.1).unwrap();
        let x = Unit3::new(second.0 * Vec3::X).unwrap();
        let y = Unit3::new(second.0 * Vec3::Y).unwrap();
        let axes = Rigid::<Work, Tool>::from_axes(second.1, x, y, 1e-12).unwrap();
        let composed = a.then(b);

        assert_rigid_json_stable(a);
        assert_rigid_json_stable(b);
        assert_rigid_json_stable(a.inverse());
        assert_rigid_json_stable(axes);
        assert_rigid_json_stable(composed);
        assert_rigid_json_stable(composed.inverse());
        assert_rigid_json_stable(a.then(axes));
    }

    #[test]
    fn rigid_inverse_round_trips_and_preserves_metric(
        rotation in rotation(),
        translation in vector(),
        start in vector(),
        end in vector(),
    ) {
        let rigid = Rigid::<Part, Work>::from_rotation_translation(rotation, translation).unwrap();
        let a = rigid.apply_point(PointIn::new(start));
        let b = rigid.apply_point(PointIn::new(end));
        prop_assert!(rigid.inverse().apply_point(a).into_inner().distance(start) <= 1e-9);
        prop_assert!((a.value().distance(*b.value()) - start.distance(end)).abs() <= 1e-9);
        let decoded: Rigid<Part, Work> =
            serde_json::from_slice(&serde_json::to_vec(&rigid).unwrap()).unwrap();
        prop_assert!(a.value().distance(decoded.apply_point(PointIn::new(start)).into_inner()) <= 1e-9);

        let (Some(u), Some(v)) = (Unit3::new(start), Unit3::new(end)) else {
            return Ok(());
        };
        let rotated_u = rigid.apply_unit(UnitIn::new(u)).into_inner();
        let rotated_v = rigid.apply_unit(UnitIn::new(v)).into_inner();
        prop_assert!((rotated_u.angle_to(&rotated_v) - u.angle_to(&v)).abs() <= 1e-9);
    }

    #[test]
    fn rigid_composition_applies_in_order_and_is_associative(
        first in (rotation(), vector()),
        second in (rotation(), vector()),
        third in (rotation(), vector()),
        point in vector(),
    ) {
        let a = Rigid::<Part, Work>::from_rotation_translation(first.0, first.1).unwrap();
        let b = Rigid::<Work, Tool>::from_rotation_translation(second.0, second.1).unwrap();
        let c = Rigid::<Tool, Chart>::from_rotation_translation(third.0, third.1).unwrap();
        let point = PointIn::new(point);
        let direct = b.apply_point(a.apply_point(point)).into_inner();
        let composed = a.then(b).apply_point(point).into_inner();
        prop_assert!(direct.distance(composed) <= 1e-9);
        let left = a.then(b).then(c).apply_point(point).into_inner();
        let right = a.then(b.then(c)).apply_point(point).into_inner();
        prop_assert!(left.distance(right) <= 1e-9);
    }

    #[test]
    fn from_axes_orthogonalizes_and_builds_a_right_handed_frame(
        origin in vector(),
        rotation in rotation(),
        skew in -0.01..0.01f64,
    ) {
        let x = Unit3::new(rotation * Vec3::X).unwrap();
        let expected_y = rotation * Vec3::Y;
        let y = Unit3::new(expected_y + skew * x.get()).unwrap();
        let rigid = Rigid::<Work, Part>::from_axes(origin, x, y, 0.01).unwrap();
        let [u, v, w] = [Vec3::X, Vec3::Y, Vec3::Z]
            .map(|axis| rigid.apply_vec(VecIn::new(axis)).into_inner());
        prop_assert!(rigid.apply_point(PointIn::new(Point3::ZERO)).into_inner().distance(origin) <= 1e-9);
        prop_assert!([u, v, w].into_iter().all(|axis| (axis.length() - 1.0).abs() <= 1e-9));
        prop_assert!([u.dot(v), u.dot(w), v.dot(w)].into_iter().all(|dot| dot.abs() <= 1e-9));
        prop_assert!(u.cross(v).distance(w) <= 1e-9);
        prop_assert!(u.distance(x.get()) <= 1e-9);
        prop_assert!(v.distance(expected_y) <= 1e-9);
    }
}

#[test]
fn serde_rejects_unknown_fields() {
    let arc = r#"{"arc":{"from":[1.0,0.0,0.0],"to":[0.0,1.0,0.0],"center":[0.0,0.0,0.0],"normal":[0.0,0.0,1.0],"extra":1}}"#;
    assert!(serde_json::from_str::<chipwise_geom::Curve3>(arc).is_err());
    let aabb = r#"{"min":[0.0,0.0,0.0],"max":[1.0,1.0,1.0],"extra":1}"#;
    assert!(serde_json::from_str::<chipwise_geom::Aabb3>(aabb).is_err());
    let rigid = r#"{"rotation":[0.0,0.0,0.0,1.0],"translation":[0.0,0.0,0.0],"extra":1}"#;
    assert!(
        serde_json::from_str::<chipwise_geom::Rigid<chipwise_geom::Part, chipwise_geom::Work>>(
            rigid
        )
        .is_err()
    );
}
