use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_toolpath::{Clearance, MoveKind, Pose, clearance::RouteError};

#[test]
fn half_turn_chords_bound_the_whole_transfer_away_from_the_origin() {
    let center = Point3::new(-7., 3., 11.);
    let axis = Unit3::new(Vec3::new(3., 4., 0.)).unwrap();
    let radius = 13.;
    let tolerance = 0.007;
    for surface in [
        Clearance::Cylinder {
            point: center,
            axis,
            radius,
        },
        Clearance::Sphere { center, radius },
    ] {
        let axial = match surface {
            Clearance::Cylinder { .. } => axis.get(),
            _ => Vec3::ZERO,
        };
        let from = Pose {
            tip: center + Vec3::Z * 3.,
            axis: Unit3::Z,
        };
        let to = Pose {
            tip: center + axial * 25. - Vec3::Z * 5.,
            axis: -Unit3::Z,
        };
        let legs: Vec<_> = surface
            .replay_legs(from, to, tolerance, 512)
            .unwrap()
            .collect();
        assert_eq!(legs[0].from, from);
        assert_eq!(legs[0].kind, MoveKind::Retract);
        assert_eq!(legs.last().unwrap().to, to);
        assert_eq!(legs.last().unwrap().kind, MoveKind::Rapid);
        assert!(legs.windows(2).all(|pair| pair[0].to == pair[1].from));

        // Project each complete line into the radial plane. Its nearest
        // point, not just the two emitted endpoints, must clear the stock.
        let radial = |p: Point3| {
            let v = p - center;
            v - axial * v.dot(axial)
        };
        for leg in &legs[1..legs.len() - 1] {
            assert_eq!((leg.item, leg.kind), (1, MoveKind::Link));
            assert!(leg.from.axis.get().dot(leg.to.axis.get()) >= -1e-12);
            let a = radial(leg.from.tip);
            let b = radial(leg.to.tip);
            let d = b - a;
            let nearest = a + d * (-a.dot(d) / d.length_squared()).clamp(0., 1.);
            assert!(nearest.length() >= radius - 1e-10);
            assert!(a.length().max(b.length()) <= radius + tolerance + 1e-10);
        }
        let chords = legs.len() - 2;
        assert!(surface.replay_legs(from, to, tolerance, chords).is_ok());
        assert!(matches!(
            surface.replay_legs(from, to, tolerance, chords - 1),
            Err(RouteError::Budget)
        ));
    }
}

#[test]
fn axial_endpoint_needs_a_radial_direction_even_with_a_finite_radius() {
    let via = Clearance::Cylinder {
        point: Point3::ZERO,
        axis: Unit3::Y,
        radius: 5.,
    };
    let from = Pose {
        tip: Point3::ZERO,
        axis: Unit3::Y,
    };
    let to = Pose {
        tip: Point3::new(5., 0., 0.),
        axis: Unit3::X,
    };
    assert!(matches!(
        via.replay_legs(from, to, 0.05, 100),
        Err(RouteError::Geometry(_))
    ));
    let hinted = Pose {
        axis: Unit3::X,
        ..from
    };
    let mut legs = via.replay_legs(hinted, to, 0.05, 1).unwrap();
    assert_eq!(legs.next().unwrap().to, to);
    assert!(legs.next().is_none());
}
