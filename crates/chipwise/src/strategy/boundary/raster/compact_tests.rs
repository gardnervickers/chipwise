use super::*;

fn rect(x: f64, y: f64, w: f64, h: f64) -> chipwise_geom::Contour2 {
    Region2::rectangle(Point2::new(x, y), Point2::new(x + w, y + h))
        .unwrap()
        .components()[0]
        .outer
        .clone()
}

fn dist(p: XY, a: XY, b: XY) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = d[0] * d[0] + d[1] * d[1];
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len).clamp(0., 1.);
    chipwise_trig::hypot(p[0] - a[0] - t * d[0], p[1] - a[1] - t * d[1])
}

/// Match each compact path to its blended path and return the kept indices.
/// Rows and the first and last chord of every 12-chord turn must survive,
/// every chord must lie in the region and every skipped vertex within shift.
fn audit(region: &Region2, blended: &Paths, compact: &Paths, shift: f64) -> Vec<Vec<usize>> {
    assert_eq!(compact.len(), blended.len());
    blended
        .iter()
        .zip(compact)
        .map(|(orig, short)| {
            assert_eq!((orig.len() - 2) % 13, 0);
            let mut kept = vec![];
            let mut from = 0;
            for &q in short {
                let i = from
                    + orig[from..]
                        .iter()
                        .position(|&p| p == q)
                        .expect("subsequence");
                kept.push(i);
                from = i + 1;
            }
            let mut required = vec![0, orig.len() - 1];
            for s in (1..orig.len() - 1).step_by(13) {
                required.extend([s, s + 1, s + 11, s + 12]);
            }
            assert!(required.iter().all(|r| kept.contains(r)));
            for w in kept.windows(2) {
                let (a, b) = (orig[w[0]], orig[w[1]]);
                assert!(inside(region, a, b));
                assert!((w[0] + 1..w[1]).all(|k| dist(orig[k], a, b) <= shift + 1e-9));
            }
            kept
        })
        .collect()
}

#[test]
fn refuses_invalid_shift_and_shares_zigzag_limits() {
    let region = Region2::from_contours(vec![rect(0., 0., 4., 3.)], 1e-8).unwrap();
    for shift in [0., -0., -0.1, f64::NAN, f64::INFINITY] {
        assert_eq!(
            zigzag_compact(&region, 1., 0., shift, 4),
            Err(Refusal::InvalidSpacing)
        );
    }
    assert_eq!(
        zigzag_compact(&region, f64::NAN, 0., 0.1, 4),
        Err(Refusal::InvalidSpacing)
    );
    assert_eq!(
        zigzag_compact(&region, 1., 0., 0.1, 2),
        Err(Refusal::RasterLimit)
    );
}

#[test]
fn shift_bounds_shortcuts_on_axis_and_oblique_rasters() {
    let cases = [
        (rect(0., 0., 4., 3.), 1., 0.),
        (rect(-5., 2., 23., 14.), 1.3, 0.2),
    ];
    for (outer, pitch, angle) in cases {
        let region = Region2::from_contours(vec![outer], 1e-8).unwrap();
        let blended = zigzag(&region, pitch, angle, true, 1000).unwrap();
        assert!(blended.iter().any(|p| p.len() > 2));
        let tiny = zigzag_compact(&region, pitch, angle, f64::MIN_POSITIVE, 1000).unwrap();
        assert_eq!(tiny, blended);
        let shift = 0.1 * pitch;
        let some = zigzag_compact(&region, pitch, angle, shift, 1000).unwrap();
        let kept: usize = audit(&region, &blended, &some, shift)
            .iter()
            .map(Vec::len)
            .sum();
        assert!(kept < blended.iter().map(Vec::len).sum());
        // A convex region admits the direct chord between the kept tangents.
        let all = zigzag_compact(&region, pitch, angle, 1e6, 1000).unwrap();
        for (kept, orig) in audit(&region, &blended, &all, 1e6).iter().zip(&blended) {
            assert_eq!(kept.len(), 2 + 4 * ((orig.len() - 2) / 13));
        }
    }
}

#[test]
fn hole_on_a_shortcut_keeps_the_full_turn_valid() {
    let outer = rect(0., 0., 23., 14.);
    let (pitch, angle, shift) = (1.3, 0.2, 0.3);
    let plain = Region2::from_contours(vec![outer.clone()], 1e-8).unwrap();
    let blended = zigzag(&plain, pitch, angle, true, 1000).unwrap();
    let compact = zigzag_compact(&plain, pitch, angle, shift, 1000).unwrap();
    let kept = audit(&plain, &blended, &compact, shift);
    let (p, i, j) = kept
        .iter()
        .enumerate()
        .find_map(|(p, k)| {
            k.windows(2)
                .find(|w| w[1] > w[0] + 1)
                .map(|w| (p, w[0], w[1]))
        })
        .expect("a shortcut");
    let (a, b) = (blended[p][i], blended[p][j]);
    let mid: XY = std::array::from_fn(|n| 0.5 * (a[n] + b[n]));
    let clear = blended
        .iter()
        .flat_map(|q| q.windows(2))
        .map(|s| dist(mid, s[0], s[1]))
        .fold(f64::INFINITY, f64::min);
    assert!(clear > 1e-4);
    let s = 0.25 * clear;
    let hole = rect(mid[0] - s, mid[1] - s, 2. * s, 2. * s);
    let region = Region2::from_contours(vec![outer, hole], 1e-8).unwrap();
    assert!(!inside(&region, a, b));
    assert_eq!(zigzag(&region, pitch, angle, true, 1000).unwrap(), blended);
    let holed = zigzag_compact(&region, pitch, angle, shift, 1000).unwrap();
    audit(&region, &blended, &holed, shift);
    assert!(!holed[p].windows(2).any(|q| q == [a, b]));
}
