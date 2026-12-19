use super::*;
use chipwise_geom::Unit3;
use haecceity::geom::{Frame, Surface};

fn face(surface: Surface) -> Face {
    Face {
        surface,
        reversed: false,
        loops: vec![],
        solid: None,
        pcurves: vec![],
    }
}

#[test]
fn straight_join_keeps_a_flat_and_a_tangent_radius_on_their_own_sides() {
    let plane = face(Surface::Plane {
        frame: Frame {
            origin: [0.; 3],
            x: [1., 0., 0.],
            y: [0., 1., 0.],
            z: [0., 0., 1.],
        },
    });
    let blend = face(Surface::Cylinder {
        frame: Frame {
            origin: [0., 0., -5.],
            x: [0., 0., 1.],
            y: [0., -1., 0.],
            z: [1., 0., 0.],
        },
        radius: 5.,
    });
    let ids = BTreeMap::from([(FaceId(1), &plane), (FaceId(2), &blend)]);
    let chart: Vec<_> = [
        (-2., -1.),
        (2., -1.),
        (2., 0.),
        (2., 0.5),
        (2., 1.),
        (-2., 1.),
        (-2., 0.5),
        (-2., 0.),
    ]
    .into_iter()
    .map(|(x, y)| Point2::new(x, y))
    .collect();
    let z = |y: f64| (25. - y.max(0.).powi(2)).sqrt() - 5.;
    let rim = OpeningRim {
        normal: Unit3::Z,
        planar: false,
        vertices: chart.iter().map(|p| p.extend(z(p.y))).collect(),
        owners: [1, 1, 2, 2, 2, 2, 2, 1].map(FaceId).to_vec(),
    };
    let patch = mesh_supports(&ids, rim, chart, 0.01, 0.01, &|| false).unwrap();
    let mut area = 0.;
    for (t, &face) in patch.triangles.iter().zip(&patch.face_of) {
        let [a, b, c] = t.map(|i| patch.vertices[i as usize]);
        let tri = (b - a).cross(c - a).z / 2.;
        assert!(tri > 0.);
        area += tri;
        for p in [a, b, c, (a + b + c) / 3.] {
            assert!(if face == FaceId(1) {
                p.y <= 0.
            } else {
                p.y >= 0.
            });
            assert!((z(p.y) - p.z).abs() < 0.01);
        }
    }
    assert!((area - 8.).abs() < 1e-8);
}

#[test]
fn the_far_side_of_a_cylinder_is_not_an_extension_of_the_near_side() {
    let wall = face(Surface::Cylinder {
        frame: Frame {
            origin: [0., 0., 0.],
            x: [0., 0., 1.],
            y: [0., -1., 0.],
            z: [1., 0., 0.],
        },
        radius: 5.,
    });
    assert!(lift(&wall, Point3::new(0., 0., -5.), Point3::Z).is_none());
    assert!(lift(&wall, Point3::new(0., 1., -4.), Point3::Z).is_none());
    assert!(lift(&wall, Point3::new(0., 6., 0.), Point3::Z).is_none());
}
