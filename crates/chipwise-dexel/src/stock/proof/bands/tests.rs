use super::*;

#[test]
fn level_cylinder_agrees_with_all_eight_layer_tests() {
    let mut b = Band::new(0., 2., Component::Cutter, Radius::Line(1., 1.)).unwrap();
    b.top = 3.;
    for k in 0..3 {
        let i = (k + 1) % 3;
        let j = (k + 2) % 3;
        for sign in [-1., 1.] {
            let mut axis = [0.; 3];
            axis[k] = sign;
            for step in [[0., 0.], [2., 0.], [-2., 3.], [f64::MIN_POSITIVE, 0.]] {
                let mut end = [0.; 3];
                end[i] = step[0];
                end[j] = step[1];
                let chord = Chord {
                    start: [0.; 3],
                    end,
                    axis,
                    pad: 0.125,
                    angle: 0.,
                    ball: None,
                };
                for z in [
                    0.125,
                    0.125_f64.next_up(),
                    1.,
                    2.5,
                    2.875_f64.next_down(),
                    2.875,
                ] {
                    for x in [
                        -1.,
                        -0.875,
                        (-0.875_f64).next_up(),
                        0.,
                        0.875_f64.next_down(),
                        0.875,
                        1.,
                        3.,
                    ] {
                        for width in [0., 0.01, 0.5] {
                            let mut p = [0.; 3];
                            p[k] = sign * z;
                            p[i] = x;
                            let mut other = p;
                            other[j] += width;
                            other[i] += width;
                            other[k] += width;
                            let region = Bounds::point(p).union(Bounds::point(other));
                            let expected = (0..8).all(|n| chord.layer_inside(b, region.corner(n)));
                            assert_eq!(chord.level_contains(b, region), Some(expected));
                        }
                    }
                }
                // A valid box may still overflow a transverse dot product.
                let mut far = [f64::MAX; 3];
                far[k] = sign;
                let extreme = Bounds::point(far);
                assert_eq!(chord.level_contains(b, extreme), Some(false));
                let p = Bounds::point([0.; 3]);
                let mut tilted = chord;
                tilted.axis[i] = f64::EPSILON;
                assert_eq!(tilted.level_contains(b, p), None);
                let mut sloped = chord;
                sloped.end[k] = f64::MIN_POSITIVE;
                assert_eq!(sloped.level_contains(b, p), None);
                let tapered = Band {
                    law: Radius::Line(1., 0.9),
                    ..b
                };
                assert_eq!(chord.level_contains(tapered, p), None);
            }
        }
    }
}
