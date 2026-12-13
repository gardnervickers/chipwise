//! Scored open ends for [connect_from], against an exhaustive matching oracle.
use super::*;
use Refusal::*;

const ALLOW: Permissions = Permissions {
    reverse_passes: true,
    recut_rims: true,
};
const TOL: f64 = 1e-9;
const BOX: [f64; 4] = [0., 0., 4., 3.];
// Uneven gaps 0.5, 0.875, 0.5, 0.75; dyadic so recut sums are exact.
const UNEVEN: [f64; 5] = [0.25, 0.75, 1.625, 2.125, 2.875];

type Score<'a> = &'a dyn Fn(XY) -> Option<f64>;

fn rim([x0, y0, x1, y1]: [f64; 4]) -> Vec<XY> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]
}

fn perimeter([x0, y0, x1, y1]: [f64; 4]) -> f64 {
    2. * (x1 - x0 + y1 - y0)
}

fn span(path: &[XY]) -> f64 {
    path.windows(2)
        .map(|w| chipwise_trig::hypot(w[1][0] - w[0][0], w[1][1] - w[0][1]))
        .sum()
}

// Alternating directions; odd rows carry a kink.
fn rows(ys: &[f64], x0: f64) -> Vec<Vec<XY>> {
    ys.iter()
        .enumerate()
        .map(|(i, &y)| {
            let mut row = vec![
                [x0, y],
                [x0 + 2., y + 0.0625 * (i % 2) as f64],
                [x0 + 4., y],
            ];
            if i % 2 == 1 {
                row.reverse();
            }
            row
        })
        .collect()
}

// Counterclockwise distance from the rectangle's first corner.
fn station_on([x0, y0, x1, y1]: [f64; 4], p: XY) -> Option<f64> {
    let (w, h) = (x1 - x0, y1 - y0);
    let at = |a: f64, b: f64| (a - b).abs() <= TOL;
    let within = |v: f64, lo: f64, hi: f64| v >= lo - TOL && v <= hi + TOL;
    if at(p[1], y0) && within(p[0], x0, x1) {
        Some(p[0] - x0)
    } else if at(p[0], x1) && within(p[1], y0, y1) {
        Some(w + p[1] - y0)
    } else if at(p[1], y1) && within(p[0], x0, x1) {
        Some(w + h + x1 - p[0])
    } else if at(p[0], x0) && within(p[1], y0, y1) {
        Some(2. * w + h + y1 - p[1])
    } else {
        None
    }
}

fn point_at([x0, y0, x1, y1]: [f64; 4], s: f64) -> XY {
    let (w, h) = (x1 - x0, y1 - y0);
    if s < w {
        [x0 + s, y0]
    } else if s < w + h {
        [x1, y0 + s - w]
    } else if s < 2. * w + h {
        [x1 - (s - w - h), y1]
    } else {
        [x0, y1 - (s - 2. * w - h)]
    }
}

fn on_segment(p: XY, a: XY, b: XY) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t =
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0., 1.);
    chipwise_trig::hypot(p[0] - a[0] - t * d[0], p[1] - a[1] - t * d[1]) <= TOL
}

/// Least recut with each pass end left open: every set of doubled rim arcs
/// between neighboring ends that matches all ends but exactly two.
fn least_recut(rows: &[Vec<XY>], rects: &[[f64; 4]]) -> Vec<(XY, f64)> {
    let ends: Vec<XY> = rows
        .iter()
        .flat_map(|r| [r[0], *r.last().unwrap()])
        .collect();
    let mut arcs = vec![];
    for &r in rects {
        let mut on: Vec<(f64, usize)> = ends
            .iter()
            .enumerate()
            .filter_map(|(i, &q)| Some((station_on(r, q)?, i)))
            .collect();
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        for j in 0..on.len() {
            let ((s, i), (t, k)) = (on[j], on[(j + 1) % on.len()]);
            arcs.push((i, k, (t - s).rem_euclid(perimeter(r))));
        }
    }
    assert!(arcs.len() <= 16, "oracle is exhaustive");
    let mut best = vec![f64::INFINITY; ends.len()];
    for mask in 0u32..1 << arcs.len() {
        let mut matched = vec![0; ends.len()];
        let mut cost = 0.;
        for (bit, &(i, k, len)) in arcs.iter().enumerate() {
            if mask >> bit & 1 == 1 {
                matched[i] += 1;
                matched[k] += 1;
                cost += len;
            }
        }
        let open: Vec<usize> = (0..ends.len()).filter(|&i| matched[i] == 0).collect();
        if open.len() == 2 && matched.iter().all(|&m| m <= 1) {
            for i in open {
                best[i] = best[i].min(cost);
            }
        }
    }
    ends.into_iter().zip(best).collect()
}

fn fixed_length(rows: &[Vec<XY>], rects: &[[f64; 4]]) -> f64 {
    rows.iter().map(|r| span(r)).sum::<f64>() + rects.iter().map(|&r| perimeter(r)).sum::<f64>()
}

fn connect_length(rows: &[Vec<XY>], rects: &[[f64; 4]]) -> f64 {
    let rims: Vec<_> = rects.iter().map(|&r| rim(r)).collect();
    connect(rows, &rims, ALLOW)
        .unwrap()
        .iter()
        .map(|p| span(p))
        .sum()
}

/// Check [connect_from] against the oracle and return the open start.
fn check(rows: &[Vec<XY>], rects: &[[f64; 4]], score: Score) -> Option<XY> {
    let rims: Vec<_> = rects.iter().map(|&r| rim(r)).collect();
    let got = connect_from(rows, &rims, ALLOW, score);
    let fixed = fixed_length(rows, rects);
    let base = connect_length(rows, rects);
    let pick = least_recut(rows, rects)
        .into_iter()
        .filter(|&(_, recut)| fixed + recut <= base + TOL)
        .filter_map(|(p, recut)| Some((score(p).filter(|s| s.is_finite())?, p, recut)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, start, recut)) = pick else {
        assert!(got.is_err(), "no scored feasible end: {got:?}");
        return None;
    };
    let out = got.unwrap();
    let total: f64 = out.iter().map(|p| span(p)).sum();
    assert!(
        (total - fixed - recut).abs() < TOL,
        "{total} != {}",
        fixed + recut
    );
    assert!(total <= base + TOL);
    let open: Vec<_> = out.iter().filter(|p| p[0] != *p.last().unwrap()).collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0][0], start);
    for row in rows {
        let n = out
            .iter()
            .flat_map(|p| p.windows(row.len()))
            .filter(|w| *w == row.as_slice() || w.iter().rev().eq(row))
            .count();
        assert_eq!(n, 1, "{row:?}");
    }
    for path in &out {
        assert!(rects.iter().any(|&[x0, y0, x1, y1]| path.iter().all(|p| {
            (x0 - TOL..=x1 + TOL).contains(&p[0]) && (y0 - TOL..=y1 + TOL).contains(&p[1])
        })));
        for w in path.windows(2) {
            let mid = [(w[0][0] + w[1][0]) / 2., (w[0][1] + w[1][1]) / 2.];
            let in_row = rows.iter().any(|r| {
                r.windows(2)
                    .any(|s| s == w || (s[0] == w[1] && s[1] == w[0]))
            });
            assert!(
                in_row || rects.iter().any(|&r| station_on(r, mid).is_some()),
                "{w:?}"
            );
        }
    }
    for &r in rects {
        for k in 0..64 {
            let p = point_at(r, (k as f64 + 0.5) * perimeter(r) / 64.);
            assert!(
                out.iter()
                    .any(|path| path.windows(2).any(|w| on_segment(p, w[0], w[1]))),
                "rim gap at {p:?}"
            );
        }
    }
    Some(start)
}

fn scores() -> Vec<Box<dyn Fn(XY) -> Option<f64>>> {
    vec![
        Box::new(|p: XY| Some(p[1] + 0.01 * p[0])),
        Box::new(|p: XY| Some(0.01 * p[0] - p[1])),
        Box::new(|p: XY| Some(p[0] - 0.1 * p[1])),
        Box::new(|p: XY| Some(-p[0] - 0.3 * p[1])),
        Box::new(|p: XY| (p[1] > 1.).then_some(-p[1] - 0.01 * p[0])),
        Box::new(|p: XY| (p[1] < 1.).then_some(p[0] + p[1])),
        Box::new(|p: XY| {
            Some(if p[0] < 1. {
                f64::NAN
            } else {
                p[1] + 0.01 * p[0]
            })
        }),
        Box::new(|_: XY| None),
        Box::new(|_: XY| Some(f64::INFINITY)),
    ]
}

#[test]
fn starts_at_highest_scored_feasible_end() {
    let layouts: [&[f64]; 4] = [
        &UNEVEN,
        &[0.5, 0.625, 1.5, 2.75],
        &[0.125, 2.5],
        &[0.375, 0.5, 2.25],
    ];
    for ys in layouts {
        let rows = rows(ys, 0.);
        for score in scores() {
            check(&rows, &[BOX], &*score);
        }
    }
}

#[test]
fn infeasible_best_score_yields() {
    let rows = rows(&UNEVEN, 0.);
    // Ordinary connect doubles the short alternating arcs and leaves the top
    // arc open: recut 0.5 * 4 = 2.
    let fixed = fixed_length(&rows, &[BOX]);
    assert!((connect_length(&rows, &[BOX]) - fixed - 2.).abs() < TOL);
    let score = |p: XY| Some(0.01 * p[0] - p[1]);
    let oracle = least_recut(&rows, &[BOX]);
    let &(top, recut) = oracle
        .iter()
        .max_by(|a, b| score(a.0).unwrap().total_cmp(&score(b.0).unwrap()))
        .unwrap();
    // Opening (4, 0.25) at best pairs 0.5 + 0.5 + 0.75 + 0.875.
    assert_eq!(top, [4., 0.25]);
    assert!((recut - 2.625).abs() < TOL);
    let start = check(&rows, &[BOX], &score).unwrap();
    assert_eq!(start, [4., 2.875]);
    // Only infeasible ends scored.
    assert!(check(&rows, &[BOX], &|p| (p[1] < 1.).then_some(p[0])).is_none());
}

#[test]
fn opens_only_the_scored_ring() {
    let mut all = rows(&[0.25, 1.5, 2.25], 0.);
    // Equal savings from opening either ring make both choices feasible.
    all.extend(rows(&[0.25, 1.625, 2.25], 6.));
    let rects = [BOX, [6., 0., 10., 3.], [12., 0., 16., 3.]];
    let start = check(&all, &rects, &|p| Some(p[0] + 0.1 * p[1])).unwrap();
    assert!((6. ..=10.).contains(&start[0]));
    let start = check(&all, &rects, &|p| (p[0] < 5.).then_some(p[1] + 0.01 * p[0])).unwrap();
    assert!(start[0] <= 4.);
    for score in scores() {
        check(&all, &rects, &*score);
    }
}

#[test]
fn validation_matches_connect() {
    let one = |_: XY| Some(1.);
    let row = vec![[0., 1.], [4., 1.]];
    let r = |x: f64| rim([x, 0., x + 4., 3.]);
    let cases: Vec<(Vec<Vec<XY>>, Vec<Vec<XY>>)> = vec![
        (vec![row.clone(), row.clone()], vec![r(0.)]),
        (vec![row.clone()], vec![r(0.), r(4.)]),
        (vec![vec![[0., 1.], [6., 1.]]], vec![r(0.), r(6.)]),
        (vec![vec![[1., 1.], [2., 1.]]], vec![r(0.)]),
        (vec![vec![[0., 0.], [f64::NAN, 0.]]], vec![r(0.)]),
        (vec![], vec![r(0.)]),
        (vec![row.clone()], vec![vec![[0., 0.], [4., 0.], [0., 0.]]]),
    ];
    for (paths, rims) in cases {
        let expected = connect(&paths, &rims, ALLOW).unwrap_err();
        assert_eq!(connect_from(&paths, &rims, ALLOW, one), Err(expected));
    }
    let rims = [r(0.)];
    for (permissions, refusal) in [
        (
            Permissions {
                reverse_passes: false,
                ..ALLOW
            },
            DirectionRestricted,
        ),
        (
            Permissions {
                recut_rims: false,
                ..ALLOW
            },
            RecutRestricted,
        ),
        (Permissions::default(), DirectionRestricted),
    ] {
        assert_eq!(connect(&[row.clone()], &rims, permissions), Err(refusal));
        assert_eq!(
            connect_from(&[row.clone()], &rims, permissions, one),
            connect(&[row.clone()], &rims, permissions)
        );
    }
    assert!(connect_from(&[row], &rims, ALLOW, |_| None).is_err());
}
