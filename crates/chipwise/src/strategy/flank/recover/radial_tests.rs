use super::RevolvedFit;
use std::f64::consts::PI;

type Tri = [[f64; 3]; 3];

/// Closed outward solid swept through (z, r) rings of `n` vertices about
/// `c`, all at the same angles. A radius 0 ring closes a fan cap or apex;
/// equal z with falling radius is an upward ledge.
fn solid(n: usize, rings: &[(f64, f64)], c: [f64; 2], phase: f64) -> Vec<Tri> {
    let p = |(z, r): (f64, f64), i: usize| {
        let t = phase + 2. * PI * (i % n) as f64 / n as f64;
        [
            c[0] + r * chipwise_trig::cos(t),
            c[1] + r * chipwise_trig::sin(t),
            z,
        ]
    };
    let mut mesh = Vec::new();
    for w in rings.windows(2) {
        let (a, b) = (w[0], w[1]);
        for i in 0..n {
            if a.1 > 0. {
                mesh.push([p(a, i), p(a, i + 1), p(b, i + 1)]);
            }
            if b.1 > 0. {
                mesh.push([p(a, i), p(b, i + 1), p(b, i)]);
            }
        }
    }
    mesh
}

fn fit(mesh: &[Tri], budget: f64, want: &[(f64, f64)]) -> f64 {
    let fit = RevolvedFit::recover(mesh, 0., budget).expect("fit within budget");
    let got = &fit.profile;
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (&(z, r), &(wz, wr)) in got.iter().zip(want) {
        assert!(z == wz && (r - wr).abs() < 1e-9, "{got:?}");
    }
    assert!(fit.deviation <= budget, "{}", fit.deviation);
    fit.deviation
}

fn sag(r: f64, n: usize) -> f64 {
    r * (1. - chipwise_trig::cos(PI / n as f64))
}

#[test]
fn aligned_rings_report_exact_chord_sag() {
    for (rings, want, r) in [
        (
            vec![(0., 0.), (0., 5.), (8., 5.), (8., 0.)],
            vec![(0., 5.), (8., 5.)],
            5.,
        ),
        (
            vec![(0., 0.), (0., 6.), (5., 4.), (5., 0.)],
            vec![(0., 6.), (5., 4.)],
            6.,
        ),
    ] {
        let s = sag(r, 12);
        // The seam position must not matter.
        for phase in [0., 0.3] {
            let mesh = solid(12, &rings, [0., 0.], phase);
            assert!((fit(&mesh, s * 1.01, &want) - s).abs() < 1e-12);
            assert!(RevolvedFit::recover(&mesh, 0., s * 0.99).is_err());
        }
    }
}

#[test]
fn keep_material_corner_but_refuse_an_apex() {
    // RevolvedWall requires strictly positive radius through the top.
    let mesh = solid(16, &[(0., 0.), (0., 5.), (4., 5.), (7., 0.)], [0., 0.], 0.);
    assert!(RevolvedFit::recover(&mesh, 0., 1.).is_err());
    let mesh = solid(
        16,
        &[(0., 0.), (0., 5.), (4., 5.), (7., 3.), (7., 0.)],
        [0., 0.],
        0.,
    );
    let d = fit(&mesh, 1., &[(0., 5.), (4., 5.), (7., 3.)]);
    assert!(d >= sag(5., 16) - 1e-12, "{d}");
}

#[test]
fn ledge_requires_a_separate_floor() {
    let rings = [(0., 0.), (0., 6.), (3., 6.), (3., 4.), (7., 4.), (7., 0.)];
    let mesh = solid(12, &rings, [0., 0.], 0.);
    // Horizontal ledges cannot supply a single-valued radial wall.
    assert!(RevolvedFit::recover(&mesh, 0., 5.).is_err());
    assert!(RevolvedFit::recover(&mesh, 3., 0.2).is_ok());
}

#[test]
fn eccentric_cylinder_is_bounded_by_its_offset() {
    let rings = [(0., 0.), (0., 5.), (8., 5.), (8., 0.)];
    let mesh = solid(12, &rings, [0.5, 0.], 0.);
    // Vertices reach 5.5 at +X and only 4.5 at -X.
    let d = fit(&mesh, 3., &[(0., 5.5), (8., 5.5)]);
    assert!(d >= 1., "{d}");
    assert!(RevolvedFit::recover(&mesh, 0., 0.99).is_err());
}

#[test]
fn wall_must_be_one_conforming_cover() {
    let mesh = solid(12, &[(0., 0.), (0., 5.), (8., 5.), (8., 0.)], [0., 0.], 0.);
    assert!(RevolvedFit::recover(&mesh, 0., 1.).is_ok());
    let wall: Vec<usize> = (0..mesh.len())
        .filter(|&i| mesh[i].iter().any(|p| p[2] != mesh[i][0][2]))
        .collect();
    let (k, j) = (wall[3], wall[8]);
    let mut missing = mesh.clone();
    missing.remove(k);
    let mut doubled = mesh.clone();
    doubled.push(mesh[k]);
    // Equal triangle areas, so total area still matches.
    let mut swapped = mesh.clone();
    swapped[k] = mesh[j];
    // Open seam: one triangle no longer shares the seam vertex.
    let mut cracked = mesh.clone();
    let seam = wall
        .iter()
        .find(|&&i| mesh[i].contains(&[5., 0., 8.]))
        .unwrap();
    for v in cracked[*seam].iter_mut().filter(|v| **v == [5., 0., 8.]) {
        v[1] += 1e-6;
    }
    let mut inward = mesh.clone();
    for t in &mut inward {
        t.swap(1, 2);
    }
    // A second complete sheet would pass edge pairing alone.
    let mut nested = mesh.clone();
    nested.extend(solid(
        12,
        &[(0., 0.), (0., 4.8), (8., 4.8), (8., 0.)],
        [0., 0.],
        0.,
    ));
    for bad in [missing, doubled, swapped, cracked, inward, nested] {
        assert!(RevolvedFit::recover(&bad, 0., 1.).is_err());
    }
    assert!(RevolvedFit::recover(&mesh, 0., f64::NAN).is_err());
}

#[test]
fn infer_offset_axis_independently_of_blank_and_ring_phase() {
    let rings = [
        (-1., 0.),
        (-1., 8.),
        (0., 8.),
        (0., 5.),
        (3., 4.75),
        (8., 4.),
        (8., 0.),
    ];
    for offset in [[4., -3.], [-101., 26.5]] {
        let mut mesh = solid(41, &rings, offset, 0.31);
        assert!(RevolvedFit::recover(&mesh, 0., 0.02).is_err());
        let (centre, fit) = RevolvedFit::locate(&mesh, 0., 0.02).unwrap();
        assert!(chipwise_trig::hypot(centre.x - offset[0], centre.y - offset[1]) < 1e-11);
        assert_eq!(fit.profile.len(), 3);
        assert!((fit.inside - sag(5., 41)).abs() < 1e-11);
        assert!(fit.outside < 1e-11);
        mesh.reverse();
        let (c, other) = RevolvedFit::locate(&mesh, 0., 0.02).unwrap();
        assert_eq!(c, centre);
        assert_eq!(other.profile, fit.profile);
        assert!(RevolvedFit::locate(&mesh, 1., 0.02).is_err());
    }
}
