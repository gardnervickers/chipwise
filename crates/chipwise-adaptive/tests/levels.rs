//! Whole-level properties on small synthetic sections.

use chipwise_adaptive::{
    Input, Kind, Output, P, min_clearing_width, min_helix_room, min_strip_room, plan,
};

const R: f64 = 6.0;
const W: f64 = 1.5;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn level(domain: Vec<Vec<P>>, material: Vec<Vec<P>>) -> Output {
    plan(&Input {
        radius: R,
        width_of_cut: W,
        domain,
        material,
        cell: None,
        min_clearing_width: None,
        link_clearance: None,
        trochoid_width: None,
    })
}

fn cuts(out: &Output) -> impl Iterator<Item = &P> {
    out.motions
        .iter()
        .filter(|m| m.kind == Kind::Cut)
        .flat_map(|m| &m.points)
}

fn max_load(out: &Output) -> f32 {
    out.load.iter().copied().fold(0.0, f32::max)
}

/// A block standing in air: one spiral in from the edge clears it all.
#[test]
fn open_block_clears_as_one_spiral() {
    let out = level(
        vec![rect(-9.0, -9.0, 49.0, 39.0)],
        vec![rect(0.0, 0.0, 40.0, 30.0)],
    );
    assert!(
        out.left_area < 0.01 * out.target_area,
        "left {}",
        out.left_area
    );
    assert!(max_load(&out) <= 1.25, "load {}", max_load(&out));
    assert!(
        out.motions
            .iter()
            .all(|m| m.kind != Kind::Lift && m.kind != Kind::Helix)
    );
    let cut_motions = out.motions.iter().filter(|m| m.kind == Kind::Cut).count();
    assert!(cut_motions <= 3, "{cut_motions} cut motions");
}

/// A closed pocket: helix in, then spiral out to the walls.
#[test]
fn closed_pocket_enters_by_helix() {
    // Pocket 60 x 44 with the tool-centre domain inset by the radius.
    let out = level(
        vec![rect(6.0, 6.0, 54.0, 38.0)],
        vec![rect(0.0, 0.0, 60.0, 44.0)],
    );
    assert_eq!(out.motions[0].kind, Kind::Helix);
    // The corners beyond the tool's reach stay: 4 * (1 - pi/4) * R^2.
    let corners = 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * R * R;
    assert!(
        out.left_area < corners + 0.02 * out.target_area,
        "left {}",
        out.left_area
    );
    assert!(max_load(&out) <= 1.25, "load {}", max_load(&out));
    for p in cuts(&out) {
        assert!(
            (6.0..=54.0).contains(&p[0]) && (6.0..=38.0).contains(&p[1]),
            "{p:?}"
        );
    }
}

/// A block with a protected boss: no cut point enters the boss's keep-out.
#[test]
fn island_is_never_entered() {
    let keep_out = rect(24.0, 14.0, 56.0, 36.0);
    let out = level(
        vec![rect(-9.0, -9.0, 89.0, 59.0), keep_out],
        // Material is the block minus the boss itself, as even-odd rings.
        vec![rect(0.0, 0.0, 80.0, 50.0), rect(30.0, 20.0, 50.0, 30.0)],
    );
    assert!(
        out.left_area < 0.02 * out.target_area,
        "left {}",
        out.left_area
    );
    for p in cuts(&out) {
        let inside = p[0] > 24.01 && p[0] < 55.99 && p[1] > 14.01 && p[1] < 35.99;
        assert!(!inside, "{p:?} is inside the keep-out");
    }
    assert!(max_load(&out) <= 1.25, "load {}", max_load(&out));
}

/// A slot only a hair wider than the tool is left whole and reported.
#[test]
fn narrow_slot_is_left() {
    // 13 mm slot for a 12 mm tool: 1 mm of free width.
    let out = level(
        vec![rect(6.0, 6.0, 54.0, 7.0)],
        vec![rect(0.0, 0.0, 60.0, 13.0)],
    );
    assert!(cuts(&out).next().is_none());
    assert!(out.left_area > 0.99 * out.target_area);
}

#[test]
fn same_input_gives_the_same_path() {
    let run = || {
        level(
            vec![rect(-9.0, -9.0, 49.0, 39.0)],
            vec![rect(0.0, 0.0, 40.0, 30.0)],
        )
    };
    let (a, b) = (run(), run());
    assert_eq!(a.motions.len(), b.motions.len());
    for (m, n) in a.motions.iter().zip(&b.motions) {
        assert_eq!(m.kind, n.kind);
        assert_eq!(m.points, n.points);
    }
}

#[test]
fn empty_input_plans_nothing() {
    let out = level(Vec::new(), Vec::new());
    assert!(out.motions.is_empty());
}

/// A closed slot too narrow for a round orbit: the entry is a racetrack
/// along the slot, and the slot is then cleared.
#[test]
fn narrow_closed_slot_enters_by_racetrack() {
    // Slot 14.4 wide and 60 long: tool centres have 2.4 mm of width.
    let out = plan(&Input {
        radius: R,
        width_of_cut: W,
        domain: vec![rect(6.0, 6.0, 8.4, 54.0)],
        material: vec![rect(0.0, 0.0, 14.4, 60.0)],
        cell: None,
        min_clearing_width: Some(2.0),
        link_clearance: None,
        trochoid_width: None,
    });
    let entry = &out.motions[0];
    assert_eq!(entry.kind, Kind::Helix);
    assert_eq!(entry.points.first(), entry.points.last());
    let span = |axis: usize| {
        let values = entry.points.iter().map(|p| p[axis]);
        values.clone().fold(f64::MIN, f64::max) - values.fold(f64::MAX, f64::min)
    };
    assert!(
        span(0) < 4.0 && span(1) > 2.0 * R,
        "{} x {}",
        span(0),
        span(1)
    );
    for p in &entry.points {
        assert!((6.0..=8.4).contains(&p[0]) && (6.0..=54.0).contains(&p[1]));
    }
    let corners = 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * R * R;
    assert!(
        out.left_area < corners + 0.03 * out.target_area,
        "left {}",
        out.left_area
    );
}

/// A round bore: the spiral out ends on an even skin, with no wedge left
/// where its last lap began.
#[test]
fn bore_spiral_closes_its_last_lap() {
    let circle = |radius: f64| -> Vec<P> {
        (0..180)
            .map(|k| {
                let a = k as f64 / 180.0 * std::f64::consts::TAU;
                [20.0 + radius * a.cos(), 20.0 + radius * a.sin()]
            })
            .collect()
    };
    let out = level(vec![circle(5.0)], vec![circle(11.0)]);
    assert_eq!(out.rejected_passes, 0);
    // What stays is the wall margin: a skin under 0.1 mm round the bore.
    assert!(
        out.left_area < 0.1 * std::f64::consts::TAU * 11.0,
        "left {}",
        out.left_area
    );
}

/// A round bore whose centre region is just wider than the helix room is
/// entered by a round orbit; one just narrower has no entry at all.
#[test]
fn round_bore_is_entered_only_with_helix_room() {
    let circle = |radius: f64| -> Vec<P> {
        (0..180)
            .map(|k| {
                let a = k as f64 / 180.0 * std::f64::consts::TAU;
                [20.0 + radius * a.cos(), 20.0 + radius * a.sin()]
            })
            .collect()
    };
    let clearance = 0.05 + 2.5 * R / 24.0;
    let room = min_helix_room(R, clearance);
    let bore = |centre_radius: f64| {
        plan(&Input {
            radius: R,
            width_of_cut: W,
            domain: vec![circle(centre_radius)],
            material: vec![circle(centre_radius + R)],
            cell: None,
            min_clearing_width: None,
            link_clearance: Some(clearance),
            trochoid_width: None,
        })
    };
    let wide = bore(room + 0.05);
    let entry = wide.motions.iter().find(|m| m.kind == Kind::Helix);
    let entry = entry.expect("no helix entry");
    let reach = entry
        .points
        .iter()
        .map(|p| (p[0] - 20.0).hypot(p[1] - 20.0))
        .fold(0.0, f64::max);
    assert!(reach >= 0.25 * R - 0.01, "orbit {reach}");
    assert!(reach <= room + 0.05 - clearance, "orbit {reach}");
    let narrow = bore(room - 0.3);
    assert!(
        narrow.motions.iter().all(|m| m.kind != Kind::Helix),
        "{:?}",
        narrow.motions.iter().map(|m| m.kind).collect::<Vec<_>>()
    );
    assert!(narrow.left_area > 0.9 * narrow.target_area);
}

/// A straight strip of tool centres beside open stock, as the roughing
/// sections leave in air (#569). One `min_strip_room` wide is entered and
/// the stock within its reach cut, at any heading and wherever it falls on
/// the grid; one under the minimum clearing width is left whole.
#[test]
fn a_strip_of_the_minimum_room_is_entered_at_any_heading_and_grid_phase() {
    let r = 3.0;
    let min_width = min_clearing_width(r);
    let room = min_strip_room(r, min_width);
    // The default coarse cell, four of radius / 128.
    let cell = r / 32.0;
    let strip = |heading: f64, shift: f64, width: f64| {
        let (s, c) = heading.to_radians().sin_cos();
        let turned = |ring: Vec<P>| -> Vec<P> {
            ring.into_iter()
                .map(|[x, y]| [20.0 + x * c - y * s, 20.0 + x * s + y * c])
                .collect()
        };
        plan(&Input {
            radius: r,
            width_of_cut: 0.9,
            domain: vec![turned(rect(-15.0, shift, 15.0, shift + width))],
            // 0.3 mm of stock 0.7 mm off the strip's edge, well in reach.
            material: vec![turned(rect(-12.0, -1.0, 12.0, -0.7))],
            cell: None,
            min_clearing_width: Some(min_width),
            link_clearance: Some(0.05 + 2.5 * r / 24.0),
            trochoid_width: None,
        })
    };
    for heading in [0.0, 17.0, 45.0] {
        for phase in [0.0, 0.25, 0.5, 0.75] {
            let case = format!("{heading}° shifted {phase} cell");
            let shift = phase * cell;
            let entered = strip(heading, shift, room);
            assert!(
                entered.left_area < 0.02 * entered.target_area,
                "{case}: {} of {} mm² left",
                entered.left_area,
                entered.target_area
            );
            let narrow = strip(heading, shift, min_width - 0.05);
            assert!(cuts(&narrow).next().is_none(), "{case}");
            assert!(narrow.left_area > 0.99 * narrow.target_area, "{case}");
        }
    }
}

/// A small pocket in a large part is planned in a window round its stock,
/// and the far boundary of the part does not disturb it.
#[test]
fn small_pocket_on_a_large_part_is_planned_in_a_window() {
    let pocket = |domain: Vec<Vec<P>>| level(domain, vec![rect(0.0, 0.0, 60.0, 44.0)]);
    let alone = pocket(vec![rect(6.0, 6.0, 54.0, 38.0)]);
    // The same pocket with free space far away on every side.
    let far = pocket(vec![
        rect(6.0, 6.0, 54.0, 38.0),
        rect(-400.0, -400.0, -300.0, 500.0),
        rect(300.0, -400.0, 500.0, 500.0),
        rect(-400.0, 400.0, 500.0, 500.0),
        rect(-400.0, -400.0, 500.0, -300.0),
    ]);
    assert_eq!(far.motions[0].kind, Kind::Helix);
    assert!((far.left_area - alone.left_area).abs() < 0.01 * alone.target_area);
    for p in cuts(&far) {
        assert!((6.0..=54.0).contains(&p[0]) && (6.0..=38.0).contains(&p[1]));
    }
}

/// A pass along the walls of a square pocket goes through each corner of
/// the domain and does not cross it on a chord.
#[test]
fn wall_pass_reaches_the_corners_of_a_square_pocket() {
    let out = level(
        vec![rect(6.0, 6.0, 54.0, 38.0)],
        vec![rect(0.0, 0.0, 60.0, 44.0)],
    );
    for corner in [[6.0, 6.0], [54.0, 6.0], [54.0, 38.0], [6.0, 38.0]] {
        let nearest = cuts(&out)
            .map(|p| ((p[0] - corner[0]).powi(2) + (p[1] - corner[1]).powi(2)).sqrt())
            .fold(f64::INFINITY, f64::min);
        assert!(nearest < 0.05, "{corner:?}: {nearest}");
    }
}

/// A closed slot barely wider than the tool is cut with trochoidal loops:
/// one helix, one pass, no links, and the slot is cleared to its corners.
#[test]
fn narrow_slot_is_cut_with_trochoids() {
    // Tool radius 3; the centre has a 17 x 3.2 mm strip.
    let strip = rect(10.0, 10.0, 27.0, 13.2);
    let stock = rect(7.0, 7.0, 30.0, 16.2);
    let slot = |trochoid_width| {
        plan(&Input {
            radius: 3.0,
            width_of_cut: 0.9,
            domain: vec![strip.clone()],
            material: vec![stock.clone()],
            cell: None,
            min_clearing_width: Some(3.0),
            link_clearance: None,
            trochoid_width,
        })
    };
    let out = slot(Some(3.75));
    let kinds: Vec<Kind> = out.motions.iter().map(|m| m.kind).collect();
    let shape: Vec<String> = out
        .motions
        .iter()
        .map(|m| {
            let (lo, hi) = m.points.iter().fold(
                ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
                |(lo, hi), p| {
                    (
                        [lo[0].min(p[0]), lo[1].min(p[1])],
                        [hi[0].max(p[0]), hi[1].max(p[1])],
                    )
                },
            );
            format!(
                "{:?} {} points x {:.2}..{:.2} y {:.2}..{:.2}",
                m.kind,
                m.points.len(),
                lo[0],
                hi[0],
                lo[1],
                hi[1]
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [Kind::Helix, Kind::Cut],
        "{shape:#?} left {}",
        out.left_area
    );
    // What stays is the stock outside the strip's reach: the four corners
    // of the 23 x 9.2 mm pocket beyond a 3 mm tool, and the wall margin.
    let corners = 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 9.0;
    assert!(
        out.left_area < corners + 2.5,
        "left {} {shape:#?}",
        out.left_area
    );
    for p in cuts(&out) {
        assert!(
            (10.0..=27.0).contains(&p[0]) && (10.0..=13.2).contains(&p[1]),
            "{p:?}"
        );
    }
    // The ordinary passes need many more moves for the same slot.
    let ordinary = slot(None);
    assert!(ordinary.motions.len() > 10 * out.motions.len());
}

/// Reads a level in the form `adaptive-drv` takes: `RADIUS WIDTH_OF_CUT`,
/// then `D n x y ...` domain rings and `M n x y ...` material rings.
fn level_file(text: &str) -> (f64, f64, Vec<Vec<P>>, Vec<Vec<P>>) {
    let mut lines = text.lines();
    let head: Vec<f64> = lines
        .next()
        .unwrap()
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    let (mut domain, mut material) = (Vec::new(), Vec::new());
    for line in lines {
        let mut words = line.split_whitespace();
        let Some(tag) = words.next() else { continue };
        let values: Vec<f64> = words.skip(1).map(|v| v.parse().unwrap()).collect();
        let ring: Vec<P> = values.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
        match tag {
            "D" => domain.push(ring),
            _ => material.push(ring),
        }
    }
    (head[0], head[1], domain, material)
}

/// A 10 mm tool in the deep pocket either side of an 8 mm boss: two
/// banana-shaped lobes with no room anywhere for a round helix. The widest
/// point of a lobe had no room for a racetrack either, and the level left
/// that lobe standing while the levels above and below cleared it (#204).
/// A racetrack where the lobe has room for one enters it at every level.
#[test]
fn a_lobe_with_no_helix_room_is_entered_by_a_racetrack() {
    let (radius, width_of_cut, domain, material) =
        level_file(include_str!("fixtures/boss-lobes.level.txt"));
    let out = plan(&Input {
        radius,
        width_of_cut,
        domain,
        material,
        cell: None,
        min_clearing_width: Some(3.0),
        link_clearance: Some(0.05 + 2.5 * radius / 24.0),
        trochoid_width: Some((1.25 * radius).max(3.0)),
    });
    // The levels above and below leave about 107 mm²: the corners and the
    // strips beside the boss the tool does not fit.
    assert!(out.left_area < 120.0, "{} mm² left", out.left_area);
}

/// A flat across a round bar, centred on the bar's axis, at the level just
/// above the flat: a closed pocket whose entry orbit is centred within a
/// hair of Y zero. Worked out from the angle, the orbit's last point
/// missed its first by a rounding error there, and the application refused
/// the whole operation for an entry orbit that was not a closed loop
/// (#232). Every entry orbit ends exactly where it starts.
#[test]
fn an_entry_orbit_near_an_axis_ends_where_it_starts() {
    let (radius, width_of_cut, domain, material) =
        level_file(include_str!("fixtures/bar-flat-on-axis.level.txt"));
    let out = plan(&Input {
        radius,
        width_of_cut,
        domain,
        material,
        cell: None,
        min_clearing_width: Some(3.0),
        link_clearance: Some(0.05 + 2.5 * radius / 24.0),
        trochoid_width: Some((1.25 * radius).max(3.0)),
    });
    let orbits: Vec<_> = out
        .motions
        .iter()
        .filter(|motion| motion.kind == Kind::Helix)
        .collect();
    assert!(!orbits.is_empty());
    for orbit in orbits {
        assert_eq!(orbit.points.first(), orbit.points.last());
        // The orbit of this pocket sits on the bar's axis.
        let centre = orbit.points.iter().map(|p| p[1]).sum::<f64>() / orbit.points.len() as f64;
        assert!(centre.abs() < 0.1, "{centre}");
    }
}

/// Moving one of two round pockets changes its phase on the planning grid.
/// A fitting entry and opening disc do not depend on which way a principal
/// axis happens to point in the raster.
#[test]
fn compact_pockets_use_the_adaptive_front_across_grid_phases() {
    // Give the polygon itself the required inscribed radius. Its vertices
    // sit farther out than the sides by the chord sag.
    for (radius, extra) in [(3., 0.06), (4., 0.12)] {
        let cell = radius / 32.;
        let clearance = 0.05 + 2.5 * radius / 24.;
        let minimum = (0.5 * min_clearing_width(radius)).max(0.25 * radius + clearance);
        let apothem = minimum + extra * cell;
        let room = apothem / (std::f64::consts::PI / 128.).cos();
        for i in [0, 1, 7, 11, 13, 25] {
            let dx = cell * f64::from(i) / 32.;
            let dy = cell * f64::from((i * 13) % 32) / 32.;
            let centres = [[0., 0.], [4. * radius + dx, 4. * radius + dy]];
            let rings = |r: f64| {
                centres
                    .map(|[x, y]| {
                        (0..128)
                            .map(|k| {
                                let a = f64::from(k) * std::f64::consts::TAU / 128.;
                                [x + r * a.cos(), y + r * a.sin()]
                            })
                            .collect()
                    })
                    .to_vec()
            };
            for enabled in [true, false] {
                let out = plan(&Input {
                    radius,
                    width_of_cut: 0.18 * radius,
                    domain: rings(room),
                    material: rings(room + radius),
                    cell: None,
                    min_clearing_width: Some(min_clearing_width(radius)),
                    link_clearance: Some(clearance),
                    trochoid_width: enabled.then_some(1.25 * radius),
                });
                let case = format!("radius {radius}, shift {dx}/{dy}, trochoids {enabled}");
                let entries: Vec<_> = out
                    .motions
                    .iter()
                    .filter(|m| m.kind == Kind::Helix)
                    .collect();
                assert_eq!(entries.len(), 2, "{case}");
                for [x, y] in centres {
                    let distance = |p: &P| (p[0] - x).hypot(p[1] - y);
                    let entry = entries
                        .iter()
                        .find(|m| distance(&m.points[0]) < room)
                        .unwrap_or_else(|| panic!("{case}"));
                    assert!(
                        entry
                            .points
                            .iter()
                            .all(|p| distance(p) <= apothem - clearance + 1e-9),
                        "{case}"
                    );
                    assert!(
                        cuts(&out).any(|p| distance(p) > apothem - 0.1 && distance(p) < room),
                        "{case}"
                    );
                }
                assert!(!out.load.is_empty() && max_load(&out) <= 1.25, "{case}");
                assert!(
                    out.left_area < 0.05 * out.target_area,
                    "{case}: {} mm² left",
                    out.left_area
                );
            }
        }
    }
}

#[test]
fn compact_notched_pocket_cannot_enter_through_the_notch() {
    // A notch runs from the top edge past the centroid. No arm has
    // enough room to open a 2.25 mm disc.
    let out = plan(&Input {
        radius: 3.,
        width_of_cut: 0.56,
        domain: vec![vec![
            [-1.15, -1.15],
            [1.15, -1.15],
            [1.15, 1.15],
            [0.3, 1.15],
            [0.3, -0.35],
            [-0.3, -0.35],
            [-0.3, 1.15],
            [-1.15, 1.15],
        ]],
        material: vec![rect(-4.15, -4.15, 4.15, 4.15)],
        cell: None,
        min_clearing_width: Some(2.25),
        link_clearance: Some(0.3625),
        trochoid_width: Some(3.75),
    });
    assert!(out.motions.is_empty());
    assert_eq!(out.left_area, out.target_area);
}

#[test]
fn parallel_necks_between_rooms_share_one_entry() {
    let mut island = rect(15., 4., 35., 24.);
    island.reverse();
    let run = |trochoid_width| {
        plan(&Input {
            radius: 4.,
            width_of_cut: 1.2,
            domain: vec![rect(0., 0., 50., 28.), island.clone()],
            material: vec![rect(-4., -4., 54., 32.)],
            cell: None,
            min_clearing_width: Some(3.),
            link_clearance: Some(0.4),
            trochoid_width,
        })
    };
    let out = run(Some(5.));
    assert_eq!(
        out.motions.iter().filter(|m| m.kind == Kind::Helix).count(),
        1
    );
    assert!(out.left_area <= run(None).left_area);
    for [x, y] in [[7., 14.], [25., 2.], [25., 26.], [43., 14.]] {
        assert!(cuts(&out).any(|p| (p[0] - x).hypot(p[1] - y) <= 4.));
    }
}

#[test]
fn cropped_stock_does_not_extend_a_strip_beyond_its_domain() {
    // Long cleared approaches put a domain wall outside the local field.
    // Exercise both ends of both axes, with a translated origin.
    for vertical in [false, true] {
        for far in [false, true] {
            let map = |[x, y]: P| {
                let u = if far { 80. - x } else { x };
                if vertical {
                    [y + 13., u - 21.]
                } else {
                    [u - 21., y + 13.]
                }
            };
            let out = plan(&Input {
                radius: 3.,
                width_of_cut: 0.9,
                domain: vec![rect(0., -1.7, 80., 1.7).into_iter().map(map).collect()],
                material: vec![rect(37., -4.7, 83., 4.7).into_iter().map(map).collect()],
                cell: None,
                min_clearing_width: Some(min_clearing_width(3.)),
                link_clearance: Some(0.3625),
                trochoid_width: Some(3.75),
            });
            assert!(out.left_area < 15., "uncleared area {}", out.left_area);
            for p in out.motions.iter().flat_map(|m| &m.points) {
                let u = p[vertical as usize] + 21.;
                let y = p[!vertical as usize] - 13.;
                assert!(
                    (0. ..=80.).contains(&u) && y.abs() <= 1.7,
                    "vertical={vertical} far={far} escaped at {p:?}"
                );
            }
        }
    }
}

#[test]
fn empty_turns_are_trimmed_at_both_ends_without_losing_disjoint_stock() {
    for angle in [0_f64, 0.42, 1.57] {
        let (s, c) = angle.sin_cos();
        let ring = |lo, hi, y: f64| {
            rect(lo, -y, hi, y)
                .into_iter()
                .map(|[x, y]| [c * x - s * y, s * x + c * y])
                .collect()
        };
        let out = plan(&Input {
            radius: 3.,
            width_of_cut: 0.9,
            domain: vec![ring(0., 55., 1.7)],
            material: vec![ring(14., 19., 4.7), ring(30., 39., 4.7)],
            cell: None,
            min_clearing_width: Some(min_clearing_width(3.)),
            link_clearance: Some(0.3625),
            trochoid_width: Some(3.75),
        });
        assert!(out.left_area < 2., "at {angle}: {} left", out.left_area);
        // The cutter cannot touch either patch beyond a radius plus
        // one orbit diameter, a turn of advance and one coarse cell.
        let reach = 3. + 3.4 + 0.9 + 3. / 32.;
        for &[x, y] in out.motions.iter().flat_map(|m| &m.points) {
            let t = c * x + s * y;
            assert!((14. - reach..=39. + reach).contains(&t), "at {angle}: {t}");
        }
        // Independent coverage witnesses near both ends of both bands.
        for x in [14., 19., 30., 39.] {
            for y in [-4.5, 4.5] {
                assert!(
                    cuts(&out)
                        .any(|p| (p[0] - (c * x - s * y)).hypot(p[1] - (s * x + c * y)) <= 3.)
                );
            }
        }
    }
}
