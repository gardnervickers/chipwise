use super::*;

const EPS: f64 = 1e-9;

fn spaced(
    a: XY,
    b: XY,
    step: f64,
    tip_step: f64,
    remaining: usize,
    f: impl Fn(XY) -> Point3 + Copy,
) -> Option<Vec<Point3>> {
    spaced_edge(a, b, step, tip_step, remaining, move |p| Ok(f(p))).unwrap()
}

/// Uniform contact fractions from `a`, start included and end excluded,
/// with both the contact step and the projected chord within their caps.
fn check(a: XY, b: XY, step: f64, tip_step: f64, f: impl Fn(XY) -> Point3, pts: &[Point3]) {
    let n = pts.len();
    assert!(n >= 1);
    for (i, p) in pts.iter().enumerate() {
        let t = i as f64 / n as f64;
        let q = f([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        assert!((*p - q).length() <= EPS, "vertex {i}: {p:?} != {q:?}");
    }
    let contact = chipwise_trig::hypot(b[0] - a[0], b[1] - a[1]) / n as f64;
    assert!(contact <= step + EPS, "contact step {contact} > {step}");
    let end = f(b);
    for (i, w) in pts
        .iter()
        .chain([&end])
        .collect::<Vec<_>>()
        .windows(2)
        .enumerate()
    {
        let chord = (*w[1] - *w[0]).length();
        assert!(chord <= tip_step + EPS, "chord {i}: {chord} > {tip_step}");
    }
}

#[test]
fn expansion_is_capped_by_guide_chord() {
    let f = |[x, y]: XY| Point3::new(x, y + 3. * x, -2.);
    let (a, b) = ([0., 0.], [4., 0.]);
    let pts = spaced(a, b, 10., 1., 100, f).unwrap();
    // 4·√10 ≈ 12.65 mm of guide needs at least 13 chords.
    assert!(pts.len() >= 13);
    check(a, b, 10., 1., f, &pts);
}

#[test]
fn contraction_is_capped_by_contact_step() {
    let f = |[x, y]: XY| Point3::new(0.25 * x, 0.25 * y, 0.);
    let (a, b) = ([0., 0.], [8., 0.]);
    let pts = spaced(a, b, 1., 1., 100, f).unwrap();
    assert!(pts.len() >= 8);
    check(a, b, 1., 1., f, &pts);
}

#[test]
fn curved_guide_is_not_judged_by_its_endpoints() {
    // Endpoints share Y, so their chord equals the 4 mm contact length,
    // while the 2 mm swell makes each of 8 even chords about 2 mm long.
    let f = |[x, y]: XY| {
        Point3::new(
            x,
            y + 2. * chipwise_trig::sin(std::f64::consts::PI * x),
            -2.,
        )
    };
    let (a, b) = ([0., 0.], [4., 0.]);
    let pts = spaced(a, b, 10., 0.5, 1000, f).unwrap();
    assert!(pts.len() > 8);
    check(a, b, 10., 0.5, f, &pts);
}

#[test]
fn exact_multiple_stays_exact_on_linear_mapping() {
    let f = |[x, y]: XY| Point3::new(x, y, 0.);
    let (a, b) = ([0., 0.], [10., 0.]);
    for (step, tip) in [(2.5, 100.), (100., 2.5), (2.5, 2.5)] {
        let pts = spaced(a, b, step, tip, 100, f).unwrap();
        let xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
        assert_eq!(xs, [0., 2.5, 5., 7.5], "step {step}, tip {tip}");
        check(a, b, step, tip, f, &pts);
    }
}

#[test]
fn invalid_spacing_and_coincident_contacts_refuse() {
    let f = |[x, y]: XY| Point3::new(x, y, 0.);
    let (a, b) = ([0., 0.], [1., 0.]);
    for bad in [0., -1., f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(spaced(a, b, bad, 0.1, 100, f).is_none(), "step {bad}");
        assert!(spaced(a, b, 0.1, bad, 100, f).is_none(), "tip {bad}");
    }
    assert!(spaced(a, a, 0.1, 0.1, 100, f).is_none());
}

#[test]
fn output_budget_is_enforced() {
    let f = |[x, y]: XY| Point3::new(x, y, 0.);
    let (a, b) = ([0., 0.], [10., 0.]);
    assert!(spaced(a, b, 2.5, 100., 0, f).is_none());
    assert!(spaced(a, b, 2.5, 100., 3, f).is_none());
    assert_eq!(spaced(a, b, 2.5, 100., 4, f).unwrap().len(), 4);
    // The guide cap counts against the same budget.
    let steep = |[x, y]: XY| Point3::new(x, y + 3. * x, -2.);
    assert!(spaced(a, b, 100., 1., 4, steep).is_none());
}

#[test]
fn reverse_edge_visits_the_same_guide() {
    let f = |[x, y]: XY| Point3::new(x, x * x - 0.5 * y, -2.);
    let (a, b) = ([0., 0.], [3., 1.]);
    let fwd = spaced(a, b, 0.7, 0.4, 1000, f).unwrap();
    let rev = spaced(b, a, 0.7, 0.4, 1000, f).unwrap();
    check(a, b, 0.7, 0.4, f, &fwd);
    check(b, a, 0.7, 0.4, f, &rev);
    assert_eq!(fwd.len(), rev.len());
    let fwd_full: Vec<Point3> = fwd.into_iter().chain([f(b)]).collect();
    let rev_full: Vec<Point3> = rev.into_iter().chain([f(a)]).collect();
    for (p, q) in fwd_full.iter().zip(rev_full.iter().rev()) {
        assert!((*p - *q).length() <= EPS, "{p:?} != {q:?}");
    }
}
