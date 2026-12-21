//! The motion itself must account for removal, including the transition to
//! the next front. Use a scalar replay independent of the scanline sweeps.

use chipwise_adaptive::{Input, Kind, Output, P, plan_continuous};
use std::cell::Cell;
mod common;
use common::{plan, time};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn section(domain: Vec<Vec<P>>, material: Vec<Vec<P>>) -> Input {
    Input {
        radius: 2.,
        width_of_cut: 0.65,
        domain,
        material,
        cell: Some(1. / 32.),
        min_clearing_width: Some(1.5),
        link_clearance: Some(0.24),
    }
}

// These coupons use integral bounds. Padding and chart offsets are whole
// multiples of the pitch, so the world lattice agrees without using the
// kernel's origin, coordinate transforms or stock code.
fn check_replay(input: &Input, out: &Output) {
    let (left, contacts) = replay(input, out);
    assert_eq!(out.left_area, left);
    assert_eq!(contacts, out.load.len());
}

fn replay(input: &Input, out: &Output) -> (f64, usize) {
    let c = input.cell.unwrap();
    let r = input.radius;
    let mut material = Vec::new();
    for ring in &input.material {
        let [lo, _, hi, _] = ring[..] else {
            panic!("rectangular coupon expected")
        };
        for y in (lo[1] / c) as i32..(hi[1] / c) as i32 {
            for x in (lo[0] / c) as i32..(hi[0] / c) as i32 {
                material.push([(f64::from(x) + 0.5) * c, (f64::from(y) + 0.5) * c]);
            }
        }
    }
    assert_eq!(out.target_area, material.len() as f64 * c * c);
    let mut previous = None;
    let mut contacts = 0;
    for m in &out.motions {
        assert!(m.points.len() >= 2);
        if let Some(q) = previous {
            assert_eq!(m.points[0], q, "gap before {:?}", m.kind)
        }
        previous = m.points.last().copied();
        if m.kind == Kind::Lift {
            continue;
        }
        if m.kind == Kind::Helix {
            assert_eq!(m.points.first(), m.points.last())
        }
        for segment in m.points.windows(2) {
            let [a, b] = [segment[0], segment[1]];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            assert!(len > 1e-9, "degenerate {:?} at {a:?}", m.kind);
            let before = material.len();
            material.retain(|p| {
                let (x, y) = (p[0] - a[0], p[1] - a[1]);
                if x.abs() > r + dx.abs() || y.abs() > r + dy.abs() {
                    return true;
                }
                let t = ((x * dx + y * dy) / (len * len)).clamp(0., 1.);
                if (x - t * dx).powi(2) + (y - t * dy).powi(2) > r * r {
                    return true;
                }
                assert_ne!(m.kind, Kind::Link, "travel cut live material at {p:?}");
                if m.kind == Kind::Cut {
                    let width = r + (dx * y - dy * x) / len;
                    assert!(
                        width <= input.width_of_cut.min(r) + 1e-9,
                        "{width} at {p:?} on {a:?} -> {b:?}"
                    );
                }
                false
            });
            if m.kind == Kind::Cut && before != material.len() {
                contacts += 1
            }
        }
    }
    assert!(out.load.iter().all(|v| (0.0..=1.0).contains(v)));
    (material.len() as f64 * c * c, contacts)
}

#[test]
fn outside_entry_and_pocket_use_only_their_emitted_sweeps() {
    let mut input = section(vec![rect(-4., -4., 20., 13.)], vec![rect(0., 0., 16., 9.)]);
    let outside = plan(&input);
    assert_eq!(outside.left_area, 0.);
    assert!(
        outside
            .motions
            .iter()
            .all(|m| matches!(m.kind, Kind::Cut | Kind::Link))
    );
    check_replay(&input, &outside);

    input.domain = vec![rect(2., 2., 14., 7.)];
    let inside = plan(&input);
    assert_eq!(inside.motions[0].kind, Kind::Helix);
    assert!(inside.motions.iter().any(|m| m.kind == Kind::Link));
    let corners = (4. - std::f64::consts::PI) * input.radius.powi(2);
    assert!(inside.left_area < corners + 2., "left {}", inside.left_area);
    check_replay(&input, &inside);
}

#[test]
fn super_radius_width_uses_the_same_climb_limit_everywhere() {
    let mut input = section(vec![rect(-4., -4., 20., 13.)], vec![rect(0., 0., 16., 9.)]);
    input.width_of_cut = input.radius;
    let at_radius = plan(&input);
    input.width_of_cut = 1.6 * input.radius;
    let above_radius = plan(&input);
    assert!(!at_radius.motions.is_empty());
    assert_eq!(at_radius.motions.len(), above_radius.motions.len());
    for (a, b) in at_radius.motions.iter().zip(&above_radius.motions) {
        assert_eq!((a.kind, &a.points), (b.kind, &b.points));
    }
    check_replay(&input, &above_radius);
}

#[test]
fn disjoint_chambers_enter_independently_without_erasing_the_bridge() {
    let mut input = section(
        vec![rect(1.5, 1.5, 8.5, 5.5), rect(13.5, 1.5, 18.5, 5.5)],
        vec![rect(0., 0., 10., 7.), rect(12., 0., 20., 7.)],
    );
    input.radius = 1.5;
    input.width_of_cut = 0.38;
    let out = plan(&input);
    assert_eq!(
        out.motions.iter().filter(|m| m.kind == Kind::Helix).count(),
        2
    );
    assert!(out.motions.iter().any(|m| m.kind == Kind::Lift));
    assert!(out.left_area < 8., "left {}", out.left_area);
    check_replay(&input, &out);
}

#[test]
fn stop_inside_transition_search_discards_the_trial_and_retry_is_deterministic() {
    let input = section(vec![rect(2., 2., 14., 7.)], vec![rect(0., 0., 16., 9.)]);
    let stop = Cell::new(false);
    let cancelled = plan_continuous(&input, &|| stop.get(), &|path, travel| {
        if !travel.is_empty() {
            stop.set(true)
        }
        time(path, travel)
    });
    assert!(stop.get() && cancelled.is_err());
    let (first, retry) = (plan(&input), plan(&input));
    assert_eq!(first.motions.len(), retry.motions.len());
    for (a, b) in first.motions.iter().zip(&retry.motions) {
        assert_eq!((a.kind, &a.points), (b.kind, &b.points));
    }
    assert_eq!(first.left_area, retry.left_area);
    assert_eq!(first.load, retry.load);
}

#[test]
fn impossible_entries_and_empty_stock_are_distinct_from_bad_inputs() {
    let mut input = section(vec![rect(2., 2., 9., 2.5)], vec![rect(0., 0., 11., 4.5)]);
    let blocked = plan(&input);
    assert!(blocked.target_area > 0. && blocked.motions.is_empty());
    assert_eq!(blocked.target_area, blocked.left_area);
    input.material.clear();
    assert_eq!(plan(&input).target_area, 0.);
    input.material.push(rect(0., 0., 11., 4.5));
    let bad = |i: &Input| assert!(plan_continuous(i, &|| false, &time).is_err());
    bad(&Input {
        link_clearance: Some(f64::NAN),
        ..input.clone()
    });
    bad(&Input {
        radius: 0.,
        ..input.clone()
    });
    bad(&Input {
        width_of_cut: 5.,
        ..input.clone()
    });
    bad(&Input {
        cell: Some(1e-10),
        ..input.clone()
    });
    bad(&Input {
        material: vec![rect(-1e50, 0., 1e50, 9.)],
        ..input
    });
}

#[test]
fn a_straight_front_cannot_jump_over_an_opening() {
    // A thin strip across the mouth hides a much deeper channel. The
    // guide appears straight, with both ends constrained by a wall.
    for (r, width, angle) in [(2., 2., 0.0_f64), (3., 6., 0.41), (1.5, 4.5, 1.57)] {
        let x = 0.5 - r;
        let y = 2. * r + width;
        let end = 10. * r;
        let rotate = |[a, b]: P| {
            [
                a * angle.cos() - b * angle.sin(),
                a * angle.sin() + b * angle.cos(),
            ]
        };
        let domain = [
            [-4. * r, -r],
            [x, -r],
            [x, r],
            [end, r],
            [end, y - r],
            [x, y - r],
            [x, y + r],
            [-4. * r, y + r],
        ];
        let material = [
            [0., -r],
            [0.5, -r],
            [0.5, 0.],
            [end + r, 0.],
            [end + r, y],
            [0.5, y],
            [0.5, y + r],
            [0., y + r],
        ];
        let input = Input {
            radius: r,
            width_of_cut: r * 0.3,
            domain: vec![domain.map(rotate).to_vec()],
            material: vec![material.map(rotate).to_vec()],
            cell: None,
            min_clearing_width: Some(r * 0.75),
            link_clearance: Some(0.12 * r),
        };
        let out = plan(&input);
        assert!(
            out.left_area < 2. * r * r,
            "radius {r}, width {width}, left {}",
            out.left_area
        );
        assert!(out.motions.iter().all(|m| m.kind != Kind::Helix));
        let reaches_back = out
            .motions
            .iter()
            .filter(|m| m.kind == Kind::Cut)
            .flat_map(|m| &m.points)
            .any(|[a, b]| a * angle.cos() + b * angle.sin() >= end - 0.1 * r);
        assert!(reaches_back);
    }
}

#[test]
fn incoming_stock_controls_the_start_and_the_return() {
    // A partially open channel already has room for the cutter at one
    // end. A full pass through material may never masquerade as travel.
    let input = section(vec![rect(-5., 2., 16., 5.)], vec![rect(3., 0., 18., 7.)]);
    let with_links = plan(&input);
    let slow = plan_continuous(&input, &|| false, &|p, t| {
        if t.is_empty() {
            time(p, t)
        } else {
            time(p, t) * 100.
        }
    })
    .unwrap();
    // This channel has a single straight return at each step. Making
    // travel expensive cannot turn those same clear chords into cuts.
    let returns = |out: &Output| {
        out.motions
            .iter()
            .filter(|m| m.kind == Kind::Link)
            .map(|m| m.points.clone())
            .collect::<Vec<_>>()
    };
    assert!(!returns(&with_links).is_empty());
    assert_eq!(returns(&with_links), returns(&slow));
    for out in [&with_links, &slow] {
        assert!(out.motions.iter().all(|m| m.kind != Kind::Helix));
        assert!(out.left_area < 5., "left {}", out.left_area);
        check_replay(&input, out);
    }
}

#[test]
fn crossing_a_neck_and_establishing_an_entry_are_independent() {
    // Two rooms share a centre corridor. A thin one admits a bare centre
    // but cannot support the turn. Neither room may be abandoned.
    for (r, gap) in [(2., 0.12), (3., 0.7)] {
        let lo = 3. - gap / 2.;
        let hi = 3. + gap / 2.;
        let shape = [
            [0., 0.],
            [5., 0.],
            [5., lo],
            [10., lo],
            [10., 0.],
            [15., 0.],
            [15., 6.],
            [10., 6.],
            [10., hi],
            [5., hi],
            [5., 6.],
            [0., 6.],
        ];
        let mut input = section(
            vec![shape.map(|[x, y]| [r * x, r * y]).to_vec()],
            vec![
                rect(-r, -r, 6. * r, 7. * r),
                rect(6. * r, (lo - 1.) * r, 9. * r, (hi + 1.) * r),
                rect(9. * r, -r, 16. * r, 7. * r),
            ],
        );
        input.radius = r;
        input.cell = None;
        input.link_clearance = Some(0.12 * r);
        input.width_of_cut = 0.3 * r;
        input.min_clearing_width = None;
        let out = plan(&input);
        let cuts = || {
            out.motions
                .iter()
                .filter(|m| m.kind == Kind::Cut)
                .flat_map(|m| &m.points)
        };
        assert!(cuts().any(|p| p[0] < r));
        assert!(cuts().any(|p| p[0] > 14. * r));
        assert!(out.load.iter().all(|&w| w <= 1.));
        if gap < 0.5 {
            assert_eq!(
                out.motions.iter().filter(|m| m.kind == Kind::Helix).count(),
                2
            );
        } else {
            assert!(cuts().any(|p| (7. * r..8. * r).contains(&p[0])));
            input.min_clearing_width = Some(r);
            let limited = plan(&input);
            assert!(limited.left_area > out.left_area + r * r);
        }
    }
}

fn long_pocket(vertical: bool) -> Input {
    let shape = |allowance: f64| {
        let (x, y) = if vertical { (14., 28.) } else { (28., 14.) };
        rect(-allowance, -allowance, x + allowance, y + allowance)
    };
    let mut input = section(vec![shape(0.)], vec![shape(2.)]);
    input.cell = Some(1. / 16.);
    input
}

// Four inaccessible corners and a skin one represented cell thick
// around the coupon perimeter.
fn wall_allowance(input: &Input) -> f64 {
    let corners = (4. - std::f64::consts::PI) * input.radius.powi(2);
    corners + 2. * (32. + 18.) * input.cell.unwrap()
}

#[test]
fn long_pockets_use_both_ends_before_crossing_the_floor_repeatedly() {
    for vertical in [false, true] {
        let input = long_pocket(vertical);
        let out = plan_continuous(&input, &|| false, &|p, _| time(p, 0..0)).unwrap();
        let entries: Vec<_> = out
            .motions
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (m.kind == Kind::Helix).then_some(i))
            .collect();
        assert_eq!(entries.len(), 2);
        assert!(
            out.motions[entries[0] + 1..entries[1]]
                .iter()
                .any(|m| m.kind == Kind::Cut)
        );
        assert_eq!(out.motions[entries[1] - 1].kind, Kind::Lift);
        // Count all XY motion, even the extra entry and the transfer to it.
        // Keep the overhead below half the ideal straight cutting length.
        let distance: f64 = out
            .motions
            .iter()
            .flat_map(|m| m.points.windows(2))
            .map(|p| (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1]))
            .sum();
        assert!(
            distance < 1.5 * out.target_area / input.width_of_cut,
            "{distance} mm"
        );
        assert!(out.left_area < wall_allowance(&input));
        check_replay(&input, &out);
    }
}

#[test]
fn partial_stock_at_the_far_end_does_not_get_an_extra_entry() {
    let mut input = long_pocket(false);
    // A small pre-existing hole lies inside the far opening. It does
    // not itself give the cutter a free landing.
    input.material.push(rect(20., 6., 22., 8.));
    let out = plan(&input);
    assert_eq!(
        out.motions.iter().filter(|m| m.kind == Kind::Helix).count(),
        1
    );
    assert!(out.left_area < wall_allowance(&input));
}

#[test]
fn a_coarser_circle_realization_still_keeps_the_following_cuts_within_load() {
    let input = section(vec![rect(2., 2., 14., 9.)], vec![rect(0., 0., 16., 11.)]);
    let error = 0.04;
    let mut out =
        chipwise_adaptive::plan_with_entry_error(&input, error, &|| false, &time).unwrap();
    assert!(!out.load.is_empty());
    // A different phase after the seam and a coarser angular step than
    // the explicit alternative. No original station except the landing.
    let opening = &mut out.motions[0];
    let circle = opening.circle.unwrap();
    let n = 17;
    assert!(circle.radius * (1. - (std::f64::consts::PI / n as f64).cos()) <= error);
    let landing = opening.points[0];
    opening.points = (0..n)
        .map(|i| {
            let (s, c) = (std::f64::consts::TAU * i as f64 / n as f64).sin_cos();
            [
                circle.centre[0] + circle.radius * c,
                circle.centre[1] + circle.radius * s,
            ]
        })
        .collect();
    opening.points.push(landing);
    let (left, contacts) = replay(&input, &out);
    assert!(left <= out.left_area);
    assert!(contacts <= out.load.len());
}

#[test]
fn narrow_open_strip_respects_the_directed_width_without_a_ramp() {
    // A 2 mm tool has 0.375 mm travel across this channel. The width
    // lies on the independent replay grid and rules out a round ramp.
    let mut strip = Input {
        radius: 1.,
        width_of_cut: 0.2,
        cell: Some(1. / 128.),
        link_clearance: Some(0.05 + 2.5 / 24.),
        min_clearing_width: None,
        material: vec![rect(0., 0., 4., 2.375)],
        domain: vec![rect(-5., 1., 3., 1.375)],
    };
    let out = plan(&strip);
    assert!(out.motions.iter().all(|m| m.kind != Kind::Helix));
    assert!(out.left_area < 0.75);
    check_replay(&strip, &out);

    strip.domain = vec![rect(1., 1., 3., 1.375)];
    let closed = plan(&strip);
    assert!(closed.motions.is_empty());
    assert_eq!(closed.left_area, closed.target_area);
}

#[test]
fn a_tapering_strip_stays_visible_up_to_the_straight_wall() {
    // Two strokes almost clear a wedge. The last stroke must follow the
    // reachable stock as it thins, even between rows of legal coarse nodes.
    for (r, angle, cells) in [
        (3., 0.0_f64, 128.),
        (2., 0.37, 128.),
        (2., std::f64::consts::FRAC_PI_2, 128.),
        (3., 0., 96.),
    ] {
        let (s, c) = angle.sin_cos();
        let rotate = |[x, y]: P| [x * c - y * s, x * s + y * c];
        let h = 6. * r;
        let pitch = r / cells;
        for phase in [0., 1., 2., 3.] {
            let depth = 0.8 * r;
            // A positive requested leave shifts the protected wall across the stock grid.
            let leave = phase * pitch;
            let mut input = section(
                vec![
                    rect(r + leave, -h - 3. * r, 8. * r, h + 3. * r)
                        .into_iter()
                        .map(rotate)
                        .collect(),
                ],
                vec![
                    [
                        [0., -h],
                        [depth - 0.05 * r, -h],
                        [depth + 0.05 * r, h],
                        [0., h],
                    ]
                    .map(rotate)
                    .to_vec(),
                ],
            );
            input.radius = r;
            input.width_of_cut = 0.4 * r;
            input.cell = Some(pitch);
            let out = plan(&input);
            assert!(out.load.iter().all(|&load| load <= 1.));
            // Require overlapping cutter discs on the whole line at one
            // cell beyond the wall margin. No credit between samples.
            let limit = 0.0115 + pitch;
            let mut intervals = Vec::new();
            for cut in out.motions.iter().filter(|m| m.kind == Kind::Cut) {
                for &[x, y] in &cut.points {
                    assert!(x * c + y * s >= r + leave + 0.01 - 1e-9);
                }
                for ab in cut.points.windows(2) {
                    let [x, y] = ab[0];
                    let dx = ab[1][0] - x;
                    let dy = ab[1][1] - y;
                    let n = (dx.hypot(dy) / pitch).ceil() as usize;
                    for k in 0..=n {
                        let t = k as f64 / n as f64;
                        let (x, y) = (x + t * dx, y + t * dy);
                        let u = x * c + y * s - leave - limit;
                        if u <= r {
                            let half = (r * r - u * u).sqrt();
                            let v = y * c - x * s;
                            intervals.push((v - half, v + half));
                        }
                    }
                }
            }
            intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut y = -h + r;
            for (start, end) in intervals {
                if start > y {
                    break;
                }
                y = y.max(end);
            }
            assert!(y >= h - r, "gap at {y}, R{r}, angle {angle}, phase {phase}");
        }
    }
}
