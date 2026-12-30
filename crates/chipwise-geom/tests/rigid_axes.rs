//! Literal frame axes, independent of quaternion and trigonometric roundoff.
use chipwise_geom::{
    Chart, Part, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3, VecIn, Work,
    glam::{DMat4, DQuat},
};
use std::collections::HashSet;

fn orientations() -> Vec<(Unit3, Unit3)> {
    let axes = [
        Unit3::X,
        Unit3::Y,
        Unit3::Z,
        Unit3::NEG_X,
        Unit3::NEG_Y,
        Unit3::NEG_Z,
    ];
    axes.into_iter()
        .flat_map(|x| axes.map(|y| (x, y)))
        .filter(|(x, y)| x.get().dot(y.get()) == 0.)
        .collect()
}

#[test]
fn literal_basis_is_exact_for_every_depth_and_remount() {
    let origin = Point3::new(4.5, -6.25, 7.125);
    let mut encodings = HashSet::new();
    let mut keys = HashSet::new();
    for (x, y) in orientations() {
        let a = Rigid::<Chart, Part>::from_axes(origin, x, y, 0.).unwrap();
        let text = serde_json::to_string(&a).unwrap();
        let decoded = serde_json::from_str::<Rigid<Chart, Part>>(&text).unwrap();
        assert_eq!(a, decoded);
        assert_eq!(serde_json::to_string(&decoded).unwrap(), text);
        assert!(encodings.insert(text));
        assert_eq!(a.representation_bits(), decoded.representation_bits());
        assert!(keys.insert(a.representation_bits()));
        let (x, y) = (x.get(), y.get());
        let z = x.cross(y);
        let expected =
            DMat4::from_cols(x.extend(0.), y.extend(0.), z.extend(0.), origin.extend(1.));
        assert_eq!(decoded.to_matrix(), expected);
        for (v, target) in [(Vec3::X, x), (Vec3::Y, y), (Vec3::Z, z)] {
            assert_eq!(
                a.apply_unit(UnitIn::new(Unit3::from_unit(v).unwrap()))
                    .into_inner()
                    .get(),
                target
            );
            assert_eq!(a.inverse().apply_vec(VecIn::new(target)).into_inner(), v);
        }
        for depth in [-1_048_576., -0.5, 0., 1. / 32., 16_777_216.] {
            let local = Point3::new(0.0625, -0.125, depth);
            let part = origin + x * local.x + y * local.y + z * depth;
            assert_eq!(decoded.apply_point(PointIn::new(local)).into_inner(), part);
            assert_eq!(
                a.inverse().apply_point(PointIn::new(part)).into_inner(),
                local
            );
        }
        assert_eq!(a.then(a.inverse()), Rigid::identity());
        for (u, v) in orientations() {
            let b = Rigid::<Part, Work>::from_axes(-origin, u, v, 0.).unwrap();
            let c = a.then(b);
            assert_eq!(c.to_matrix(), b.to_matrix() * expected);
            assert_eq!(c.inverse(), b.inverse().then(a.inverse()));
            assert_eq!(
                serde_json::from_value::<Rigid<Chart, Work>>(serde_json::to_value(c).unwrap())
                    .unwrap(),
                c
            );
        }
    }
    assert_eq!(encodings.len(), 24);
}

#[test]
fn inverse_and_repeated_quarter_turns_do_not_leak_across_axes() {
    type Mount = Rigid<Part, Part>;
    let turn = Mount::from_axes(Vec3::new(0., 2., -3.), Unit3::X, Unit3::Z, 0.).unwrap();
    let mut pose = Mount::identity();
    for _ in 0..1024 {
        pose = pose.then(turn);
        let v = Vec3::new(1. / 16., 1. / 32., 1e24);
        let rotated = pose.apply_vec(VecIn::new(v));
        assert_eq!(pose.inverse().apply_vec(rotated).into_inner(), v);
        assert_eq!(pose.apply_point(PointIn::new(v)).into_inner().x, v.x);
    }
    assert_eq!(pose, Mount::identity());
    let arbitrary =
        Mount::from_rotation_translation(DQuat::from_rotation_y(0.73), Vec3::new(1., 2., 3.))
            .unwrap();
    let p = PointIn::new(Point3::new(1.3, -5., 6.));
    for (a, b) in [(turn, arbitrary), (arbitrary, turn)] {
        let direct = b.apply_point(a.apply_point(p)).into_inner();
        assert!(a.then(b).apply_point(p).into_inner().distance(direct) < 1e-13);
    }
}

#[test]
fn adjacent_rotations_do_not_acquire_a_cardinal_identity() {
    type Mount = Rigid<Part, Part>;
    let exact = Mount::from_axes(Point3::ZERO, Unit3::X, Unit3::Z, 0.).unwrap();
    let encode = |t: Mount| serde_json::to_string(&t).unwrap();
    let mut identities = HashSet::from([encode(exact)]);
    let c = std::f64::consts::FRAC_1_SQRT_2;
    for w in [c.next_down(), c, c.next_up()] {
        let q = DQuat::from_xyzw(c, 0., 0., w);
        let t = Mount::from_rotation_translation(q, Vec3::ZERO).unwrap();
        assert_eq!(t.to_matrix(), DMat4::from_quat(q));
        assert_ne!(exact, t);
        assert_ne!(exact.representation_bits(), t.representation_bits());
        assert!(identities.insert(encode(t)));
        assert_eq!(serde_json::from_str::<Mount>(&encode(t)).unwrap(), t);
    }
    // Even an adjacent representable component must take the ordinary
    // axes route before Gram-Schmidt can mask the original difference.
    for y in [
        0_f64.next_down(),
        0_f64.next_up(),
        -f64::EPSILON,
        f64::EPSILON,
    ] {
        let near = Unit3::from_unit(Vec3::new(0., y, 1.)).unwrap();
        let t = Mount::from_axes(Point3::ZERO, Unit3::X, near, 0.).unwrap();
        assert_ne!(exact, t);
        assert_ne!(exact.representation_bits(), t.representation_bits());
        assert_ne!(encode(exact), encode(t));
        assert!(serde_json::to_value(t).unwrap()["rotation"].is_array());
        assert_eq!(serde_json::from_str::<Mount>(&encode(t)).unwrap(), t);
    }
}

#[test]
fn invalid_or_ambiguous_frames_are_refused() {
    type Mount = Rigid<Chart, Part>;
    for rotation in [
        r#"{"signed_axes":[1,2,-3]}"#,
        r#"{"signed_axes":[1,2,1]}"#,
        r#"{"signed_axes":[0,2,3]}"#,
        r#"{"signed_axes":[-128,2,3]}"#,
        r#"{"signed_axes":[4,1,3]}"#,
        r#"{"signed_axes":[1,2]}"#,
        r#"{"signed_axes":[1,3,-2],"quaternion":[0,0,0,1]}"#,
        r#"{"signed_axes":[1,3,-2],"signed_axes":[1,-3,2]}"#,
        r#"[[1,3,-2]]"#,
        "[0,0,0,0]",
    ] {
        let input = format!(r#"{{"rotation":{rotation},"translation":[0,0,0]}}"#);
        assert!(serde_json::from_str::<Mount>(&input).is_err(), "{input}");
    }
    assert!(Mount::from_axes(Point3::NAN, Unit3::X, Unit3::Y, 0.).is_err());
    assert!(Mount::from_axes(Point3::ZERO, Unit3::X, Unit3::Z, f64::NAN).is_err());
    assert!(Mount::from_axes(Point3::ZERO, Unit3::X, Unit3::Z, -0.1).is_err());
    assert!(Mount::from_axes(Point3::ZERO, Unit3::X, Unit3::NEG_X, 1.).is_err());
}
