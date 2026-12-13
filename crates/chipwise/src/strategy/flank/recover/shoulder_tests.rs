//! Shoulder discovery on a rail whose narrow top stands on two floors.
use super::ThroughFits;
use chipwise_geom::{Point3, PointIn, Unit3, UnitIn};

type Tri = [[f64; 3]; 3];

/// Section (t, z), counterclockwise. A 20 mm base, 4 mm tall, carries a top
/// that is 12 mm wide at the z = 4 floors and narrows to 8 mm at z = 12. The
/// +t wall drafts 1 mm inward over 8 mm, the -t wall 3 mm.
const RAIL: [[f64; 2]; 8] = [
    [-10., 0.],
    [10., 0.],
    [10., 4.],
    [6., 4.],
    [5., 12.],
    [-3., 12.],
    [-6., 4.],
    [-10., 4.],
];
const RAIL_CAPS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 3],
    [0, 3, 6],
    [0, 6, 7],
    [6, 3, 4],
    [6, 4, 5],
];
/// The same drafted walls continued to the underside: no intermediate floor.
const BLOCK: [[f64; 2]; 4] = [[-6., 0.], [6., 0.], [5., 12.], [-3., 12.]];
const BLOCK_CAPS: [[usize; 3]; 2] = [[0, 1, 2], [0, 2, 3]];
const LENGTH: f64 = 40.;

/// Extrude a section along s in [0, LENGTH] into a closed, conforming,
/// outward mesh. Rail s runs along part +Y and t along part -X, a proper
/// rotation, so neither chart axis coincides with its part axis.
fn prism(section: &[[f64; 2]], caps: &[[usize; 3]]) -> Vec<Tri> {
    let at = |s: f64, [t, z]: [f64; 2]| [-t, s, z];
    let mut mesh = Vec::new();
    for (i, &p) in section.iter().enumerate() {
        let q = section[(i + 1) % section.len()];
        let (p0, p1, q1, q0) = (at(0., p), at(0., q), at(LENGTH, q), at(LENGTH, p));
        mesh.extend([[p0, p1, q1], [p0, q1, q0]]);
    }
    for &cap in caps {
        let [a, b, c] = cap.map(|i| section[i]);
        mesh.push([at(LENGTH, a), at(LENGTH, b), at(LENGTH, c)]);
        mesh.push([at(0., a), at(0., c), at(0., b)]);
    }
    mesh
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9
}

#[test]
fn both_shoulders_of_a_rail_are_found_in_any_triangle_order() {
    let origin = Point3::new(1.5, -2., 4.);
    let up = Unit3::Z;
    let mesh = prism(&RAIL, &RAIL_CAPS);
    let mut shuffled = mesh.clone();
    shuffled.reverse();
    shuffled.rotate_left(5);
    shuffled.iter_mut().for_each(|tri| tri.rotate_left(1));
    for order in [mesh, shuffled] {
        let found = ThroughFits::shoulders(&order, origin, up, 1e-6).unwrap();
        assert_eq!(found.len(), 2);
        let mut outward = Vec::new();
        for shoulder in &found {
            let axis = |u: Unit3| shoulder.frame.apply_unit(UnitIn::new(u)).into_inner().get();
            let (x, y, z) = (axis(Unit3::X), axis(Unit3::Y), axis(Unit3::Z));
            let at_origin = shoulder.frame.apply_point(PointIn::new(Point3::ZERO));
            assert!((at_origin.into_inner() - origin).length() < 1e-9);
            assert!((z - up.get()).length() < 1e-9);
            // Outward across the rail (part X); the cut runs along part Y.
            assert!(near(y.x.abs(), 1.) && near(x.y.abs(), 1.));
            outward.push(y);
            // Chart Y of a part point is (P - origin) . y. The +t wall
            // (outward -X) has foot t = 6 and top t = 5; the -t wall has
            // foot t = -6 and top t = -3. Both floors are at z = 4.
            let (foot, top, draft) = if y.x < 0. {
                (6. + 1.5, 5. + 1.5, 1. / 8.)
            } else {
                (6. - 1.5, 3. - 1.5, 3. / 8.)
            };
            let ends = [0., LENGTH].map(|s| (s - origin.y) * x.y);
            let span = [ends[0].min(ends[1]), ends[0].max(ends[1])];
            let fits = &shoulder.fits;
            assert!(near(fits.span[0], span[0]) && near(fits.span[1], span[1]));

            let ruled = fits
                .ruled
                .as_ref()
                .expect("planar draft admits a ruled fit");
            assert!(near(ruled.foot.0, 0.) && near(ruled.foot.1, foot));
            assert!(near(ruled.top, 8.));
            assert_eq!(ruled.stations.len(), 2);
            for (i, &(sx, q)) in ruled.stations.iter().enumerate() {
                assert!(near(sx, span[i]) && near(q, draft));
            }
            assert!(ruled.deviation <= 1e-6);

            let ext = fits.extruded.as_ref().expect("constant section");
            assert!(super::super::validate(&ext.profile).is_ok());
            let (first, last) = (ext.profile[0], *ext.profile.last().unwrap());
            assert!(near(first.0, 0.) && near(first.1, foot));
            assert!(near(last.0, 8.) && near(last.1, top));
            assert!(ext.deviation <= 1e-6);
        }
        assert!(near(outward[0].dot(outward[1]), -1.));
    }
}

#[test]
fn faces_at_the_top_or_underside_are_not_shoulders() {
    for (mesh, up, height) in [
        (prism(&RAIL, &RAIL_CAPS), -Unit3::Z, 0.),
        (prism(&BLOCK, &BLOCK_CAPS), Unit3::Z, 12.),
        (prism(&RAIL, &RAIL_CAPS), Unit3::Z, 0.5),
    ] {
        let origin = Point3::new(1.5, -2., height);
        assert!(
            ThroughFits::shoulders(&mesh, origin, up, 1e-6)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn invalid_inputs_do_not_report_an_empty_search() {
    use super::FitError;
    let mut mesh = prism(&RAIL, &RAIL_CAPS);
    for (origin, budget) in [(Point3::ZERO, -1.), (Point3::splat(f64::NAN), 0.01)] {
        assert_eq!(
            ThroughFits::shoulders(&mesh, origin, Unit3::Z, budget).unwrap_err(),
            FitError::Input
        );
    }
    mesh[0][0][0] = f64::INFINITY;
    assert_eq!(
        ThroughFits::shoulders(&mesh, Point3::ZERO, Unit3::Z, 0.01).unwrap_err(),
        FitError::Input
    );
}
