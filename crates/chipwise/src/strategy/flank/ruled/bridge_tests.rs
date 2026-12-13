//! Staged sweeps checked against an independent swept-cylinder model on a
//! raised floor. Each pose is a flat cylinder of radius R whose end disc
//! touches the planned contact. A slice at lateral offset dx keeps the
//! in-plane points within sqrt(R²-dx²) of the axis and above the disc.
use super::*;

const R: f64 = 3.;
const FLOOR: f64 = 7.5;
const TOP: f64 = 13.5;
const FOOT: f64 = -4.;
const OUTER: f64 = -2.5;
const LIMITS: Limits = Limits {
    leave_min: 0.2,
    leave_max: 0.5,
    width: 0.8,
};
// A reversal across a 0.4 mm facet, and a draft that vanishes over 0.3 mm.
const REVERSAL: &[Vertex] = &[(0., 0.05), (6., 0.16), (6.4, 0.13), (18., 0.22)];
const VANISHING: &[Vertex] = &[(-10., 0.24), (2., 0.02), (2.3, 0.), (12., 0.)];

fn mill(flute: f64) -> Cutter {
    Cutter::new(CutterShape::Flat { diameter: 2. * R }, flute).unwrap()
}

fn draft(k: &[Vertex], x: f64) -> f64 {
    let i = k.partition_point(|p| p.0 <= x).clamp(1, k.len() - 1);
    let ((a, q), (b, r)) = (k[i - 1], k[i]);
    q + (r - q) * (x - a) / (b - a)
}

fn wall(k: &[Vertex], x: f64, z: f64) -> f64 {
    FOOT - draft(k, x) * (z - FLOOR)
}

// The traversal holds the end settings beyond both ends of the path.
fn pose(stroke: &Stroke, x: f64) -> Cut {
    let p = &stroke.path;
    if p.is_empty() {
        return stroke.start;
    }
    let x = x.clamp(p[0].0, p[p.len() - 1].0);
    let i = p.partition_point(|v| v.0 <= x).clamp(1, p.len() - 1);
    let ((a, u), (b, v)) = (p[i - 1], p[i]);
    let f = (x - a) / (b - a);
    Cut {
        z: u.z,
        y: u.y + f * (v.y - u.y),
        slope: u.slope + f * (v.slope - u.slope),
    }
}

// Outward interval occupied at height z by the cylinder slice dx away
// from its axis, up to `flute` along the axis from the end disc.
fn slice(c: Cut, dx: f64, z: f64, flute: f64) -> Option<(f64, f64)> {
    let t = -c.slope;
    let n = chipwise_trig::hypot(t, 1.);
    let s = (R * R - dx * dx).sqrt();
    let (cz, cy) = (c.z + R * t / n, c.y + R / n);
    // axial + radial*t along the unit axis (1,-t)/n and normal (t,1)/n.
    let w = n * (z - cz);
    let (mut lo, mut hi) = (-s, s);
    if t == 0. {
        if !(0. ..=flute).contains(&w) {
            return None;
        }
    } else {
        lo = lo.max((w - flute) / t);
        hi = hi.min(w / t);
    }
    let y = |radial: f64| cy + (n * n * radial - w * t) / n;
    (lo <= hi).then(|| (y(lo), y(hi)))
}

// No pose, including those held past the ends, may enter the minimum
// allowance of any station within its radius. Both the slice edge and
// the wall are linear in height, so the lowest slice point and the top
// bound every height.
fn assert_clear(k: &[Vertex], strokes: &[Stroke]) {
    let (a, b) = (k[0].0, k[k.len() - 1].0);
    let m = ((b - a + 2. * R) / 0.05).ceil() as usize;
    for stroke in strokes {
        let grid = (0..=m).map(|i| a - R + (b - a + 2. * R) * i as f64 / m as f64);
        for x in stroke.path.iter().map(|p| p.0).chain(grid) {
            let c = pose(stroke, x);
            let t = -c.slope;
            for j in -30..=30 {
                let dx = R * j as f64 / 30.;
                let neighbor = x + dx;
                if neighbor < a || neighbor > b {
                    continue;
                }
                let s = (R * R - dx * dx).sqrt();
                let low = c.z + t * (R - s) / chipwise_trig::hypot(t, 1.);
                for z in [low + 1e-7, TOP] {
                    let Some((y, _)) = (z <= TOP).then(|| slice(c, dx, z, f64::INFINITY)).flatten()
                    else {
                        continue;
                    };
                    let keep = wall(k, neighbor, z) + LIMITS.leave_min;
                    assert!(
                        y >= keep - 1e-9,
                        "x={x}, dx={dx}, z={z}, cut={c:?}, gouge={}",
                        keep - y
                    );
                }
            }
        }
    }
}

// In each section alone, outside-in, every pass touches the previous edge,
// advances at most the width and leaves at most the maximum allowance.
fn assert_covered(k: &[Vertex], strokes: &[Stroke], flute: f64, pivot: f64) {
    let mut heights: Vec<_> = (0..=48)
        .map(|j| FLOOR + (TOP - FLOOR) * j as f64 / 48.)
        .collect();
    heights.extend([pivot - 1e-6, pivot, pivot + 1e-6]);
    for pair in k.windows(2) {
        for i in 0..=24 {
            let x = pair[0].0 + (pair[1].0 - pair[0].0) * i as f64 / 24.;
            for &z in &heights {
                let mut edge = OUTER;
                for stroke in strokes {
                    let Some((lo, hi)) = slice(pose(stroke, x), 0., z, flute) else {
                        continue;
                    };
                    if lo < edge {
                        assert!(hi + 1e-9 >= edge, "x={x}, z={z}: pass skips stock");
                        assert!(
                            edge - lo <= LIMITS.width + 1e-9,
                            "x={x}, z={z}, step={}",
                            edge - lo
                        );
                        edge = lo;
                    }
                }
                let left = edge - wall(k, x, z);
                assert!(left <= LIMITS.leave_max + 1e-9, "x={x}, z={z}, left={left}");
            }
        }
    }
}

#[test]
fn staged_sweeps_clear_neighbors_and_bound_stock_across_the_pivot() {
    let follow = |split| RuledMode::StepThenFollow {
        chord: 0.001,
        split,
    };
    for k in [REVERSAL, VANISHING] {
        let w = RuledWall {
            foot: (FLOOR, FOOT),
            top: TOP,
            stations: k,
        };
        // A sliver, an intermediate, a reach-derived and a nearly full lift.
        let short = w.clearance_for_reach(6.05, 0.01).unwrap();
        for (flute, clearance) in [(22., 1e-3), (22., 1.7), (6.05, short), (22., 5.9)] {
            let minimum = FLOOR + clearance;
            for mode in [
                RuledMode::StepThenFixed,
                follow(WidthSplit::Parallel),
                follow(WidthSplit::Fixed),
            ] {
                let strokes = w
                    .plan_above_floor(OUTER, &mill(flute), LIMITS, mode, 0.001, clearance)
                    .unwrap();
                let pivot = strokes.iter().map(|s| s.start.z).fold(FLOOR, f64::max);
                // Full-width upright steps can carry the pivot past the
                // requested minimum or cover the remaining wall on their own.
                let inclined = strokes
                    .iter()
                    .position(|s| s.path.iter().any(|p| p.1.slope != 0.));
                if let Some(i) = inclined {
                    assert!(pivot >= minimum && i > 0);
                    assert_eq!(strokes[i - 1].start.z, pivot);
                    assert!(strokes[..i - 1].iter().all(|s| s.start.z < minimum));
                }
                for c in strokes
                    .iter()
                    .flat_map(|s| std::iter::once(&s.start).chain(s.path.iter().map(|p| &p.1)))
                {
                    // Upright steps stay at or below the pivot. Every
                    // inclined contact starts exactly on it.
                    assert!(c.slope <= 0. && c.z >= FLOOR && c.z <= pivot, "{c:?}");
                    assert!(c.slope == 0. || c.z == pivot, "{c:?}");
                }
                assert_clear(k, &strokes);
                assert_covered(k, &strokes, flute, pivot);
            }
        }
    }
}

#[test]
fn without_clearance_staging_is_the_direct_sweep() {
    let w = RuledWall {
        foot: (FLOOR, FOOT),
        top: TOP,
        stations: REVERSAL,
    };
    let split = WidthSplit::Parallel;
    for (staged, direct) in [
        (RuledMode::StepThenFixed, RuledMode::Fixed),
        (
            RuledMode::StepThenFollow {
                chord: 0.001,
                split,
            },
            RuledMode::Follow {
                chord: 0.001,
                split,
            },
        ),
    ] {
        let plan = |mode| {
            w.plan_above_floor(OUTER, &mill(22.), LIMITS, mode, 0.001, 0.)
                .unwrap()
        };
        let (a, b) = (plan(staged), plan(direct));
        assert_eq!(a.len(), b.len());
        for (s, t) in a.iter().zip(&b) {
            assert_eq!((s.start, &s.path), (t.start, &t.path));
        }
    }
}

#[test]
fn the_first_eligible_upright_level_includes_equality() {
    let wall = RuledWall {
        foot: (FLOOR, FOOT),
        top: TOP,
        stations: REVERSAL,
    };
    let plan = |mode, clearance| {
        wall.plan_above_floor(OUTER, &mill(22.), LIMITS, mode, 0.001, clearance)
            .unwrap()
    };
    // Take the exact representable heights after the planner's numerical
    // reserve. Use adjacent chart heights so adding the floor preserves them.
    let upright = plan(RuledMode::Levels, 0.);
    let mut raised = upright.iter().map(|s| s.start.z).filter(|&z| z > FLOOR);
    let first = raised.next().unwrap();
    let second = raised.next().unwrap();
    for mode in [
        RuledMode::StepThenFixed,
        RuledMode::StepThenFollow {
            chord: 0.001,
            split: WidthSplit::Parallel,
        },
    ] {
        for (requested, expected) in [
            (first.next_down(), first),
            (first, first),
            (first.next_up(), second),
        ] {
            let strokes = plan(mode, requested - FLOOR);
            let tilted = strokes
                .iter()
                .flat_map(|s| &s.path)
                .find(|p| p.1.slope < 0.)
                .unwrap();
            assert_eq!(tilted.1.z, expected);
        }
    }
}

#[test]
fn index_requests_follow_actual_strokes_including_degenerate_sweeps() {
    let wall = RuledWall {
        foot: (FLOOR, FOOT),
        top: TOP,
        stations: REVERSAL,
    };
    let cutter = mill(22.);
    let staged = RuledMode::StepThenFixed;
    let request = |w: RuledWall<'_>, mode| w.index_slopes(OUTER, &cutter, LIMITS, mode, 1.);
    let mut expected: Vec<_> = wall
        .plan_above_floor(OUTER, &cutter, LIMITS, staged, 0.001, 1.)
        .unwrap()
        .iter()
        .map(|s| s.start.slope)
        .collect();
    expected.dedup();
    assert!(expected.len() > 1);
    assert_eq!(request(wall, staged).unwrap(), expected);
    let following = RuledMode::StepThenFollow {
        chord: 0.001,
        split: WidthSplit::Fixed,
    };
    assert_eq!(request(wall, following), Err(Refusal::ChangingAxis));
    let uniform = RuledWall {
        stations: &[(0., 0.22), (18., 0.22)],
        ..wall
    };
    let groups = request(uniform, following).unwrap();
    assert_eq!(groups[0], 0.);
    assert!(groups.last().unwrap() < &0.);
}
