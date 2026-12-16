//! Coverage of a level by the paths the kernel emits, swept exactly and
//! measured independently of its stock bitmap.

mod common;
use chipwise_adaptive::{Input, Kind, Output, P};
use common::plan;

/// A rectangle `w` by `h` centred on `c`, turned by `angle`.
fn turned_rect(c: P, w: f64, h: f64, angle: f64) -> Vec<P> {
    let (s, k) = angle.sin_cos();
    [[-w, -h], [w, -h], [w, h], [-w, h]]
        .map(|[x, y]| [c[0] + 0.5 * (x * k - y * s), c[1] + 0.5 * (x * s + y * k)])
        .to_vec()
}

fn inside(ring: &[P], p: P) -> bool {
    let mut odd = false;
    for k in 0..ring.len() {
        let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
        {
            odd = !odd;
        }
    }
    odd
}

/// The x-interval of row `y` within `r` of segment `a`-`b`. The region is
/// convex, so it is the hull of the two end discs and the band between.
fn swept_row(a: P, b: P, r: f64, y: f64) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for c in [a, b] {
        let dy = y - c[1];
        if dy.abs() <= r {
            let half = (r * r - dy * dy).sqrt();
            lo = lo.min(c[0] - half);
            hi = hi.max(c[0] + half);
        }
    }
    let e = [b[0] - a[0], b[1] - a[1]];
    let len = e[0].hypot(e[1]);
    if len > 0.0 {
        let n = [-e[1] / len * r, e[0] / len * r];
        let band = [
            [a[0] + n[0], a[1] + n[1]],
            [b[0] + n[0], b[1] + n[1]],
            [b[0] - n[0], b[1] - n[1]],
            [a[0] - n[0], a[1] - n[1]],
        ];
        for k in 0..4 {
            let (p, q) = (band[k], band[(k + 1) % 4]);
            if (p[1] - y) * (q[1] - y) <= 0.0 && p[1] != q[1] {
                let x = p[0] + (y - p[1]) / (q[1] - p[1]) * (q[0] - p[0]);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// Area (mm²) of `material`, sampled `h` apart, that no emitted cut or
/// entry of a tool of radius `r` sweeps.
fn uncut_area(out: &Output, r: f64, material: &[P], h: f64) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in material {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let nx = ((hi[0] - lo[0]) / h).ceil() as usize;
    let ny = ((hi[1] - lo[1]) / h).ceil() as usize;
    let at = |i: usize, j: usize| [lo[0] + (i as f64 + 0.5) * h, lo[1] + (j as f64 + 0.5) * h];
    let mut cut = vec![false; nx * ny];
    for motion in out
        .motions
        .iter()
        .filter(|m| matches!(m.kind, Kind::Cut | Kind::Helix))
    {
        for pair in motion.points.windows(2) {
            let y0 = pair[0][1].min(pair[1][1]) - r;
            let y1 = pair[0][1].max(pair[1][1]) + r;
            let j0 = ((y0 - lo[1]) / h - 0.5).floor().max(0.0) as usize;
            let j1 = (((y1 - lo[1]) / h + 0.5).ceil().max(0.0) as usize).min(ny);
            for j in j0..j1 {
                let Some((x0, x1)) = swept_row(pair[0], pair[1], r, at(0, j)[1]) else {
                    continue;
                };
                let i0 = ((x0 - lo[0]) / h - 0.5).ceil().max(0.0) as usize;
                let i1 = (((x1 - lo[0]) / h - 0.5).floor() + 1.0).clamp(0.0, nx as f64) as usize;
                if i0 < i1 {
                    cut[j * nx + i0..j * nx + i1].fill(true);
                }
            }
        }
    }
    let left = (0..nx * ny)
        .filter(|&n| !cut[n] && inside(material, at(n % nx, n / nx)))
        .count();
    left as f64 * h * h
}

/// #562: a block standing in air, with no wall anywhere, is in the tool's
/// reach throughout, so the emitted paths, swept exactly, must cover all
/// of it. A spiral in from its edge ended by marching on at its centre
/// over material too thin to count as engagement; the march took that
/// material out of the kernel's stock while the pass was emitted only to
/// its last engaged step and rolled out shallower, so a thin ridge a few
/// hundredths of a millimetre wide stood between the last laps with
/// nothing left to plan for it. Three blocks that left one: two
/// orientations and two widths of cut.
#[test]
fn a_block_in_air_is_swept_wherever_the_march_removed_material() {
    let r = 3.0;
    for (a, b, angle, w) in [
        (20.0, 18.0, 0.0f64, 1.5),
        (22.0, 16.0, 28.0, 1.5),
        (18.0, 16.0, 28.0, 0.9),
    ] {
        let t = angle.to_radians();
        let c = [20.0, 15.0];
        let material = turned_rect(c, a, b, t);
        let out = plan(&Input {
            radius: r,
            width_of_cut: w,
            domain: vec![turned_rect(c, a + 4.0 * r, b + 4.0 * r, t)],
            material: vec![material.clone()],
            cell: None,
            // Exercise an explicit minimum guide width.
            min_clearing_width: Some(2.25),
            link_clearance: Some(0.05 + 2.5 * r / 24.0),
        });
        let case = format!("{a} x {b} at {angle}°, width of cut {w}");
        // The kernel's own replay of what it emitted agrees.
        assert_eq!(out.left_area, 0.0, "{case}");
        let left = uncut_area(&out, r, &material, 0.01);
        // Sampled 0.01 mm apart. A thousandth of a mm² is under two of the
        // kernel's cells, which resolve nothing finer; the ridge was 0.004
        // to 0.02 mm².
        assert!(left < 1e-3, "{case}: {left} mm² uncut");
        let load = out.load.iter().copied().fold(0.0, f32::max);
        assert!(load <= 1.0, "{case}: load {load}");
    }
}

/// The diagonal of a 90 degree R3 corner with 0.30 leave cannot be cut
/// closer than sqrt(2)*0.30 by a radius 3 tool. Measure progress toward
/// that bound from the actual swept path in two different pockets.
#[test]
fn cutting_chords_respect_the_corner_leave_at_both_headings() {
    let r = 3.;
    let leave = 0.30;
    for (w, h, degrees, sign) in [(16., 22., 0.0_f64, 1.), (14., 13., 27., -1.)] {
        let angle = degrees.to_radians();
        let input = Input {
            radius: r,
            width_of_cut: 0.9,
            domain: vec![turned_rect(
                [0., 0.],
                w - 2. * (r + leave),
                h - 2. * (r + leave),
                angle,
            )],
            material: vec![turned_rect([0., 0.], w - 2. * leave, h - 2. * leave, angle)],
            cell: None,
            min_clearing_width: Some(2.25),
            link_clearance: Some(0.3625),
        };
        let plan = plan(&input);
        let (s, c) = angle.sin_cos();
        // Rotate again so row zero is the outward corner bisector and
        // the nominal fillet centre is the origin.
        let local = |[x, y]: P| {
            let (u, v) = (sign * (x * c + y * s), y * c - x * s);
            assert!(u.abs() <= w / 2. - r - leave && v.abs() <= h / 2. - r - leave);
            let (u, v) = (u - w / 2. + r, v - h / 2. + r);
            [(u + v) / 2_f64.sqrt(), (v - u) / 2_f64.sqrt()]
        };
        let mut stock = f64::INFINITY;
        for motion in plan.motions.iter().filter(|m| m.kind == Kind::Cut) {
            for pair in motion.points.windows(2) {
                if let Some((_, high)) = swept_row(local(pair[0]), local(pair[1]), r, 0.) {
                    stock = stock.min(r - high);
                }
            }
        }
        assert!(
            stock.is_finite() && stock >= leave * 2_f64.sqrt(),
            "{degrees}° {stock}"
        );
    }
}

/// A round cutter leaves the corners of a rectangular pocket. Check the
/// whole reported residual, including stock left while turning at the wall.
/// Material starts at the origin, aligned to the planner's cell centres.
#[test]
fn wall_turns_account_for_uncut_corner_stock_at_two_tool_sizes() {
    for r in [6., 3.] {
        let centre = [30., 22.];
        let material = turned_rect(centre, 60., 44., 0.);
        let out = plan(&Input {
            radius: r,
            width_of_cut: 0.25 * r,
            domain: vec![turned_rect(centre, 60. - 2. * r, 44. - 2. * r, 0.)],
            material: vec![material.clone()],
            cell: None,
            min_clearing_width: None,
            link_clearance: None,
        });
        let left = uncut_area(&out, r, &material, out.cell);
        assert_eq!(left, out.left_area);
        let corners = (4. - std::f64::consts::PI) * r * r;
        assert!(
            left >= corners && left < corners + 0.02 * out.target_area,
            "R{r}: left {left}"
        );
    }
}
