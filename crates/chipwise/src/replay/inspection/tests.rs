use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    part::PartMesh,
    stock::{NEVER_CANCELED, PlaneGrid, Settings},
    tool::Tool,
};
use chipwise_kinematics::Xyz;
use chipwise_sim::{
    motion::{JointMove, MotionProgram, MoveKind, Timing},
    verdict::{Unjudged, sweep_with_tiles},
};
use std::f64::consts::PI;

const BOX: StockShape = StockShape::Box {
    min: [-1., -1., -0.5],
    max: [1., 1., 0.],
};
const CENTER: [f64; 3] = [0., 0., -0.125];

fn target() -> PartMesh {
    target_mapped(|point| point)
}

fn target_mapped(map: impl Fn(Point) -> Point) -> PartMesh {
    // Deliberately extends beyond the blank on +X.
    let points = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -0.25 } else { 1.125 },
                if i & 2 == 0 { -0.5 } else { 0.125 },
                if i & 4 == 0 { -0.375 } else { -0.0625 },
            ]
        })
        .map(map)
        .collect();
    PartMesh::new(
        points,
        vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ],
    )
    .unwrap()
}

fn pass(tool: usize, from: [f64; 2], to: [f64; 2]) -> JointMove {
    let at = |[x, y]: [f64; 2]| [x, y, -0.1875, 0., 0., 0.];
    let mut m = JointMove::new(MoveKind::Linear, at(from), at(to), 10., 90.);
    m.tool = Some(tool);
    m
}

// Whole blank oracle with an independently constructed move-index clock.
fn whole(moves: &[JointMove], tools: &[Tool], spacing: Option<f64>) -> Unjudged {
    whole_from(BOX, moves, tools, spacing, None)
}

fn whole_from(
    shape: StockShape,
    moves: &[JointMove],
    tools: &[Tool],
    spacing: Option<f64>,
    previous: Option<StockTransfer<'_>>,
) -> Unjudged {
    whole_against(shape, moves, tools, spacing, previous, &target())
}

fn whole_against(
    shape: StockShape,
    moves: &[JointMove],
    tools: &[Tool],
    spacing: Option<f64>,
    previous: Option<StockTransfer<'_>>,
    part: &PartMesh,
) -> Unjudged {
    let moves = moves
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut moved = JointMove::new(m.kind, m.from, m.to, i as f64, i as f64 + 1.);
            moved.tool = m.tool;
            moved.line = 1 + i;
            moved
        })
        .collect::<Vec<_>>();
    sweep_with_tiles(
        &Xyz::default(),
        &moves,
        shape,
        tools,
        Some(part),
        Settings {
            spacing,
            ..Settings::default()
        },
        previous,
        None,
        &NEVER_CANCELED,
        None,
    )
    .unwrap()
}

#[test]
fn point_samples_distinguish_floor_excess_removed_stock_and_probe_limits() {
    let p = playback(vec![pass(0, [-2., 0.], [2., 0.])]);
    let read = |point, normal, reach, clock| {
        p.inspect_surface(point, normal, reach, clock, &NEVER_CANCELED)
            .unwrap()
    };
    let floor = [-0.125, 0., -0.0625];
    let top = read(floor, [0., 0., 1.], 0.25, 0.);
    assert_eq!(top.stock, SurfaceStock::Estimated(0.0625));
    assert_eq!(top.sample_mm, Some(0.25 / SIZE as f64));
    assert!(top.pitch_mm.unwrap().into_iter().all(|pitch| pitch < 0.005));
    assert_eq!(
        read(floor, [0., 0., 1.], 0.25, 0.8).stock,
        SurfaceStock::NoneDetected
    );
    let wall = [-0.25, 0., -0.25];
    assert_eq!(
        read(wall, [1., 0., 0.], 0.25, 1.).stock,
        SurfaceStock::AtLimit
    );
    assert_eq!(
        read([1.125, 0., -0.25], [1., 0., 0.], 0.25, 1.).stock,
        SurfaceStock::NoneDetected
    );
    for (point, normal) in [([0.; 3], [0., 0., 1.]), (floor, [0., 1., 0.])] {
        let unavailable = read(point, normal, 0.25, 0.);
        assert_eq!(unavailable.stock, SurfaceStock::UnresolvedSurface);
        assert!(unavailable.pitch_mm.is_none());
    }
}

#[test]
fn oriented_surface_measures_along_the_picked_normal() {
    let rotate = |[x, y, z]: Point| [x, 0.8 * y - 0.6 * z, 0.6 * y + 0.8 * z];
    let target = target_mapped(rotate);
    let point = rotate([0., -1. / 48., -0.0625]);
    let normal = rotate([0., 0., 1.]);
    let mut cut = pass(0, [-2., point[1]], [2., point[1]]);
    cut.from[2] = -0.025;
    cut.to[2] = -0.025;
    let mut p = playback(vec![cut]);
    p.stock = whole_against(BOX, &p.motion.moves, &p.tools, None, None, &target).into();

    // The uncut layer exceeds the first window's 0.0625 mm reach, while
    // the partial cut fits inside it. Both use the same normal-ray phase.
    // A global-Z probe would report different amounts.
    for (clock, height) in [(0.1, 0.), (0.9, -0.025)] {
        let result = p
            .inspect_surface(point, normal, 0.25, clock, &NEVER_CANCELED)
            .unwrap();
        let SurfaceStock::Estimated(value) = result.stock else {
            panic!("{result:?}")
        };
        let expected = (height - point[2]) / normal[2];
        let max_pitch = result.pitch_mm.unwrap().into_iter().fold(0.0, f64::max);
        assert!(
            (expected - value).abs() <= max_pitch,
            "{value} vs {expected}"
        );
        // Compare the two-stage result to a single full-width replay at
        // identical coordinates, pitch and sample phase.
        let at = |d| add(point, scale(normal, d));
        let (_, full) = p
            .inspection_window(
                at(0.125),
                scale(normal, 0.125).map(f64::abs),
                0.25,
                1,
                &mut InspectionResources::new(InspectionBudget::surface()),
                &NEVER_CANCELED,
            )
            .unwrap();
        let full = full.unwrap();
        let step = result.sample_mm.unwrap();
        let clear = (0..SIZE)
            .find(|&i| !full.contains(at((i as f64 + 0.5) * step), clock))
            .unwrap();
        assert_eq!(value, clear as f64 * step);
    }
}

#[test]
fn surface_probe_stops_at_a_gap_beyond_the_first_window() {
    let play = playback(vec![pass(1, [-0.375, -1.], [-0.375, 1.])]);
    let wall = [-0.25, 0., -0.125];
    let sample = |clock| {
        play.inspect_surface(wall, [-1., 0., 0.], 0.2, clock, &NEVER_CANCELED)
            .unwrap()
    };
    assert_eq!(sample(0.).stock, SurfaceStock::AtLimit);
    let result = sample(1.);
    let SurfaceStock::Estimated(thickness) = result.stock else {
        panic!("{result:?}")
    };
    // The 0.125 mm cutter leaves its near edge at -0.3125 and the
    // other side of the gap at -0.4375, inside the 0.2 mm probe.
    assert!((thickness - 0.0625).abs() <= result.sample_mm.unwrap());
}

#[test]
fn side_then_flip_replays_prior_cuts_at_the_requested_resolution() {
    // The coarse playback loses this 30 µm web entirely. It lies along
    // the next setup's Z axis, with both work origins translated.
    let top = Arc::new(playback(vec![
        pass(0, [-0.515, -2.], [-0.515, 2.]),
        pass(0, [0.515, -2.], [0.515, 2.]),
    ]));
    let side_to_top = [
        0., 0., -1., -0.125, 0., 1., 0., 0., 1., 0., 0., -0.125, 0., 0., 0., 1.,
    ];
    let mut side = playback(vec![pass(1, [-1., 0.], [1., 0.])]);
    side.inspection = Source::remount(&top, side_to_top);
    side.transferred = true;
    assert!(side.can_inspect_stock());
    let first = whole(&top.motion.moves, &top.tools, Some(1. / 128.));
    let second = whole_from(
        BOX,
        &side.motion.moves,
        &side.tools,
        None,
        StockTransfer::new(&first, side_to_top),
    );
    for t in [0., 0.5, 1.] {
        let section = side
            .inspect_stock(SectionPlane::Xy, CENTER, 0.5, t, &NEVER_CANCELED)
            .unwrap();
        assert_whole(&section.stock, &second, CENTER, t);
        assert_eq!(section.stock[128 * SIZE + 156] != 0, t < 0.5);
        assert_eq!(section.stock[128 * SIZE + 184] != 0, t < 1.);
        assert_eq!(section.stock[128 * SIZE + 248], 0); // Beyond the original top
    }

    let side = Arc::new(side);
    let back_to_side = [
        -1., 0., 0., 0., 0., 1., 0., 0., 0., 0., -1., -0.25, 0., 0., 0., 1.,
    ];
    let mut back = playback(vec![pass(1, [0., -1.], [0., 1.])]);
    back.inspection = Source::remount(&side, back_to_side);
    back.transferred = true;
    let third = whole_from(
        BOX,
        &back.motion.moves,
        &back.tools,
        None,
        StockTransfer::new(&second, back_to_side),
    );
    for t in [0., 0.6, 1.] {
        let section = back
            .inspect_stock(SectionPlane::Xy, CENTER, 0.5, t, &NEVER_CANCELED)
            .unwrap();
        assert_whole(&section.stock, &third, CENTER, t);
    }
    // A dropped source does not keep large volumes alive or resurrect
    // material. A caller must retain every participating playback.
    assert_eq!(Arc::strong_count(&top), 1);
    drop(top);
    assert!(!back.can_inspect_stock());
    assert!(
        back.inspect_stock(SectionPlane::Xy, CENTER, 0.5, 0., &NEVER_CANCELED)
            .is_err()
    );

    let oblique = Frame {
        origin: [0.; 3],
        rows: [[0.8, -0.6, 0.], [0.6, 0.8, 0.], [0., 0., 1.]],
    };
    let straight = Frame {
        origin: [0.; 3],
        rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    assert!(Source::remount(&side, oblique.transform_into(straight)).is_none());
}

fn playback(moves: Vec<JointMove>) -> Playback {
    playback_on(BOX, moves)
}

fn playback_on(shape: StockShape, moves: Vec<JointMove>) -> Playback {
    let tools = [(1, 1.), (2, 0.125)]
        .map(|(number, diameter)| {
            Tool::from_shape(
                number,
                CutterShape::Flat { diameter },
                0.5,
                1.,
                diameter,
                &[],
            )
            .unwrap()
        })
        .to_vec();
    Playback {
        stock: whole_from(shape, &moves, &tools, None, None).into(),
        machine: Box::new(Xyz::default()),
        source: None,
        motion: Arc::new(MotionProgram {
            moves,
            tools: vec![1, 2],
            total: 90.,
            timing: Timing::Feed,
            findings: vec![],
            max_tip_feed_ratio: 1.,
            winding_turns_by_axis: Default::default(),
        }),
        tools,
        ops: vec![],
        transferred: false,
        volume_key: None,
        inspection: Some(Source::Blank(shape)),
        inspection_deflection_mm: None,
        inspection_complete: true,
    }
}

fn plane(center: [f64; 3]) -> PlaneGrid {
    PlaneGrid {
        origin: [center[0] - 0.25, center[1] - 0.25, center[2]],
        u: [0.5, 0., 0.],
        v: [0., 0.5, 0.],
        dims: [SIZE; 2],
    }
}

fn assert_whole(mask: &[u8], full: &Unjudged, center: [f64; 3], t: f64) {
    let expected = full.plane_section(plane(center), t).unwrap();
    let mismatches = mask
        .iter()
        .zip(&expected)
        .filter(|(a, b)| **a != u8::from(**b))
        .count();
    assert_eq!(mismatches, 0, "clock {t}");
}

#[test]
fn removal_belongs_to_the_first_cut_and_appears_only_after_contact() {
    let left = pass(0, [-0.5, -2.], [-0.5, 2.]);
    let right = pass(0, [0.5, -2.], [0.5, 2.]);
    let mut p = playback(vec![left.clone(), right, left]);
    p.ops = vec!["other".into(), "first".into(), "recut".into()];
    for (m, op) in Arc::make_mut(&mut p.motion).moves.iter_mut().zip([1, 0, 2]) {
        m.op = Some(op);
    }
    let section = |t| {
        p.inspect_stock(SectionPlane::Xy, CENTER, 0.5, t, &NEVER_CANCELED)
            .unwrap()
    };
    let mid = section(1.5);
    assert_eq!(mid.removed_by[100 * SIZE + 18], Some(1));
    assert_eq!(mid.removed_by[100 * SIZE + 220], Some(0));
    assert_eq!(mid.removed_by[246 * SIZE + 136], None);
    let end = section(3.);
    assert_eq!(end.removed_by[246 * SIZE + 136], Some(0));
    assert_eq!(end.removed_by[100 * SIZE + 18], Some(1));
    assert!(!end.removed_by.contains(&Some(2)));
    assert!(section(0.).removed_by.iter().all(Option::is_none));
}

#[test]
fn recovers_the_thin_web_and_its_edge_cut_on_the_playback_clock() {
    let playback = playback(vec![
        pass(0, [-0.515, -2.], [-0.515, 2.]),
        pass(0, [0.515, -2.], [0.515, 2.]),
        // The centreline misses the square. The cutter reaches 1/32 mm into it.
        pass(1, [-1., 0.28125], [1., 0.28125]),
        JointMove::new(
            MoveKind::Rapid,
            [0., 0., 1., 0., 0., 0.],
            [1., 0., 1., 0., 0., 0.],
            90.,
            100.,
        ),
    ]);
    assert!(playback.can_inspect_stock());
    assert!(
        !playback
            .stock
            .plane_section(plane(CENTER), 2.)
            .unwrap()
            .contains(&true)
    );
    let whole = whole(&playback.motion.moves, &playback.tools, Some(1. / 128.));
    let mut after = None;
    for t in [0., 1.5, 2., 2.5, 3., 3.9, 4.] {
        let section = playback
            .inspect_stock(SectionPlane::Xy, CENTER, 0.5, t, &NEVER_CANCELED)
            .unwrap();
        assert_eq!(section.pitch_mm, [1. / 128.; 3]);
        assert_eq!(section.size, SIZE);
        assert_whole(&section.stock, &whole, CENTER, t);
        let occupied = |x, y| section.stock[y * SIZE + x] == 1;
        if t == 1.5 {
            // At x=0.032 the leading edge reaches y=0.13 at mid-stroke.
            assert!(!occupied(144, 20));
            assert!(occupied(144, 240));
        }
        if t == 2. || t >= 3. {
            for y in 0..SIZE {
                for x in 0..SIZE {
                    assert_eq!(
                        occupied(x, y),
                        (120..136).contains(&x) && (t == 2. || y < 240)
                    );
                }
            }
        }
        if t == 3. {
            after = Some(section.stock);
        } else if t > 3. {
            assert_eq!(section.stock, *after.as_ref().unwrap());
        }
    }
    assert!(
        !playback
            .stock
            .plane_section(plane(CENTER), 2.)
            .unwrap()
            .contains(&true)
    );
}

#[test]
fn off_center_arc_enters_the_window_between_endpoints() {
    let mut arc = pass(1, [0.5, -0.5], [-0.5, -0.5]);
    arc.kind = MoveKind::Arc {
        center: [0., -0.5, -0.1875],
        normal: [0., 0., 1.],
        sweep: PI,
    };
    let playback = playback(vec![arc]);
    let full = whole(&playback.motion.moves, &playback.tools, Some(1. / 128.));
    let center = [0.013, -0.002, -0.125];
    for t in [0.5, 1.] {
        let section = playback
            .inspect_stock(SectionPlane::Xy, center, 0.5, t, &NEVER_CANCELED)
            .unwrap();
        assert_whole(&section.stock, &full, center, t);
        assert_eq!(section.stock[128 * SIZE + 128], 0);
        assert_eq!(section.stock[128 * SIZE + 50], u8::from(t < 1.));
    }
}

#[test]
fn side_sections_have_positive_up_and_keep_the_target_outside_the_blank() {
    let playback = playback(vec![pass(0, [3., 3.], [4., 4.])]);
    let get = |plane, center| {
        playback
            .inspect_stock(plane, center, 0.5, 1., &NEVER_CANCELED)
            .unwrap()
    };
    let xz = get(SectionPlane::Xz, [1., 0., 0.]);
    let yz = get(SectionPlane::Yz, [0., 0., 0.]);
    let outside = get(SectionPlane::Yz, [1.0625, 0., 0.]);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = y * SIZE + x;
            assert_eq!(xz.stock[i], u8::from(x < 128 && y < 128));
            assert_eq!(yz.stock[i], u8::from(y < 128));
            assert_eq!(outside.stock[i], 0);
            for section in [&xz, &yz, &outside] {
                assert_eq!(section.target[i], u8::from(x < 192 && y < 96));
            }
        }
    }
}

#[test]
fn limits_and_supersession_refuse_instead_of_reusing_coarse_stock() {
    let mut play = playback(vec![pass(0, [3., 3.], [4., 4.])]);
    for (center, span, clock) in [
        ([f64::NAN; 3], 1., 1.),
        ([f64::MAX; 3], 1., 1.),
        (CENTER, 0., 1.),
        (CENTER, 101., 1.),
        (CENTER, f64::NAN, 1.),
        (CENTER, 0.5, -0.1),
        (CENTER, 0.5, 1.1),
        (CENTER, 0.5, f64::NAN),
    ] {
        assert!(
            play.inspect_stock(SectionPlane::Xy, center, span, clock, &NEVER_CANCELED)
                .is_err()
        );
    }
    for span in [0.1, 100.] {
        let section = play
            .inspect_stock(SectionPlane::Xz, CENTER, span, 0., &NEVER_CANCELED)
            .unwrap();
        assert!(
            section
                .pitch_mm
                .iter()
                .all(|&p| p <= span / CELLS as f64 + 1e-12)
        );
    }
    let inspect =
        |play: &Playback| play.inspect_stock(SectionPlane::Xy, CENTER, 0.5, 0., &NEVER_CANCELED);
    play.transferred = true;
    assert!(!play.can_inspect_stock());
    assert!(inspect(&play).is_err());
    play.transferred = false;
    play.inspection = None;
    assert!(inspect(&play).is_err());
    play.inspection = Some(Source::Blank(BOX));
    Arc::make_mut(&mut play.motion).moves.clear();
    assert!(inspect(&play).is_err());
    assert!(matches!(
        play.inspect_stock(SectionPlane::Xy, CENTER, 0.5, 0., &AtomicBool::new(true)),
        Err(ReplayError::Canceled)
    ));
}

#[test]
fn supported_original_shapes_depend_on_their_work_frame_representation() {
    let frame = Frame {
        origin: [12., 45., 25.],
        rows: [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]],
    };
    assert!(Source::blank(BOX, frame, false).is_some());
    assert!(Source::blank(BOX, frame, true).is_none());
    let tilted = Frame {
        rows: [[0.8, -0.6, 0.], [0.6, 0.8, 0.], [0., 0., 1.]],
        ..frame
    };
    assert!(Source::blank(BOX, tilted, false).is_none());
    assert!(Source::blank(BAR, tilted, false).is_some());
    assert!(Source::blank(BAR, tilted, true).is_none());
}

const BAR: StockShape = StockShape::Cylinder {
    start: [0., 0., -0.5],
    end: [0., 0., 0.],
    radius: 1.,
};

#[test]
fn round_edge_matches_whole_replay_and_air_gets_no_removal_credit() {
    // The stroke crosses both the true rim and empty space within its bounds.
    let mut cut = pass(1, [0.75, -1.], [0.75, 1.]);
    cut.op = Some(0);
    let mut play = playback_on(BAR, vec![cut]);
    play.ops = vec!["slot".into()];
    let full = whole_from(BAR, &play.motion.moves, &play.tools, Some(1. / 128.), None);
    let center = [0.75, 0.625, -0.125];
    for t in [0., 0.75, 1.] {
        let section = play
            .inspect_stock(SectionPlane::Xy, center, 0.5, t, &NEVER_CANCELED)
            .unwrap();
        assert_whole(&section.stock, &full, center, t);
        let slot = SIZE * 84 + 128; // y ≈ 0.54
        let corner = SIZE * 224 + 128; // y ≈ 0.81
        assert_eq!(section.stock[slot], u8::from(t == 0.));
        assert_eq!(section.removed_by[slot], (t != 0.).then_some(0));
        assert_eq!(section.stock[corner], 0);
        assert_eq!(section.removed_by[corner], None);
    }
}

#[test]
fn tilted_cylinder_preserves_its_caps_and_radius_after_translation() {
    // Axis (3/5, 4/5, 0) in the first work frame. A translated setup
    // observes the high cap and one side. The second stroke is remote.
    let bar = StockShape::Cylinder {
        start: [-0.3, -0.4, -0.125],
        end: [0.3, 0.4, -0.125],
        radius: 0.25,
    };
    let remote = pass(1, [3., 3.], [4., 4.]);
    let prior = Arc::new(playback_on(bar, vec![remote]));
    let mut next = playback(vec![remote]);
    let shift = [
        1., 0., 0., 0.5, 0., 1., 0., 0.25, 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    next.inspection = Source::remount(&prior, shift);
    next.transferred = true;
    let section = next
        .inspect_stock(SectionPlane::Xy, CENTER, 0.5, 1., &NEVER_CANCELED)
        .unwrap();
    let mut counts = [0; 3];
    for j in 0..SIZE {
        for i in 0..SIZE {
            let x = 0.25 + (i as f64 + 0.5) / 512.;
            let y = (j as f64 + 0.5) / 512.;
            let axial = 0.6 * x + 0.8 * y;
            let radial = (0.8 * x - 0.6 * y).abs();
            // Avoid pixel/ray ties within two pitches of either surface.
            if (axial - 0.5).abs() < 0.016 || (radial - 0.25).abs() < 0.016 {
                continue;
            }
            let inside = axial < 0.5 && radial < 0.25;
            assert_eq!(section.stock[j * SIZE + i], u8::from(inside));
            if inside {
                counts[0] += 1;
            } else if axial > 0.5 {
                counts[1] += 1;
            } else {
                counts[2] += 1;
            }
        }
    }
    assert!(counts.iter().all(|&n| n > 1000));
}

#[test]
fn fine_section_of_large_bar_fits_even_when_the_whole_grid_is_refused() {
    let bar = StockShape::Cylinder {
        start: [0., -20., 0.],
        end: [0., 20., 0.],
        radius: 12.,
    };
    let (min, max) = bar.bounds().unwrap();
    assert!(Grid::new(min, max, 0.1 / CELLS as f64).is_err());
    let play = playback_on(bar, vec![pass(1, [30., 30.], [31., 31.])]);
    for (x, occupied) in [(7., 1), (10., 0)] {
        let section = play
            .inspect_stock(SectionPlane::Xz, [x, 0., 8.], 0.1, 1., &NEVER_CANCELED)
            .unwrap();
        assert!(section.stock.iter().all(|&value| value == occupied));
        assert!(
            section
                .pitch_mm
                .iter()
                .all(|&pitch| pitch <= 0.1 / CELLS as f64 + 1e-12)
        );
    }
}

#[test]
fn long_arc_keeps_the_cut_between_remote_endpoints() {
    let mut arc = pass(1, [40., -40.], [-40., -40.]);
    arc.kind = MoveKind::Arc {
        center: [0., -40., -0.1875],
        normal: [0., 0., 1.],
        sweep: PI,
    };
    let play = playback(vec![arc]);
    let center = [0., 0.05, CENTER[2]];
    let read = |clock| {
        play.inspect_stock(SectionPlane::Xy, center, 0.1, clock, &NEVER_CANCELED)
            .unwrap()
    };
    let on_arc = 48 * SIZE + SIZE / 2;
    let beyond_tool = 235 * SIZE + SIZE / 2;
    assert_eq!(read(0.1).stock[on_arc], 1);
    let after = read(1.);
    assert_eq!(after.stock[on_arc], 0);
    assert_eq!(after.stock[beyond_tool], 1);
}

#[test]
fn repeated_local_sweeps_refuse_before_ray_allocation() {
    let mut play = playback(vec![pass(0, [-1., 0.], [1., 0.])]);
    let early = |play: &Playback| {
        play.inspect_stock(SectionPlane::Xy, CENTER, 0.5, 0.45, &NEVER_CANCELED)
            .unwrap()
            .stock
    };
    let first = early(&play);
    // A valid playback can exceed the smaller local inspection budget.
    let first_move = play.motion.moves[0];
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(16_385, first_move);
    assert_eq!(early(&play), first);
    let result = play.inspect_stock(SectionPlane::Xy, CENTER, 0.5, 16_385., &NEVER_CANCELED);
    let Err(ReplayError::Failed(finding)) = result else {
        panic!("expected refusal for too many overlapping local sweeps");
    };
    assert!(finding.detail.as_deref().unwrap().contains("ray work"));
    let first_move = play.motion.moves[0];
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(MAX_MOVES + 1, first_move);
    assert!(play.can_inspect_stock());
    assert_eq!(early(&play), first);
    let result = play.inspect_stock(
        SectionPlane::Xy,
        CENTER,
        0.5,
        MAX_MOVES as f64,
        &NEVER_CANCELED,
    );
    let Err(ReplayError::Failed(finding)) = result else {
        panic!("expected refusal for too long a prefix");
    };
    assert!(finding.detail.as_deref().unwrap().contains("move budget"));
}

#[test]
fn narrow_overlapping_sweeps_fit_without_changing_first_removal() {
    let mut stroke = pass(1, [-0.035, 0.], [0.035, 0.]);
    stroke.op = Some(0);
    let mut play = playback(vec![stroke]);
    let section = |play: &Playback| {
        play.inspect_stock(
            SectionPlane::Xy,
            CENTER,
            1.5,
            play.motion.moves.len() as f64,
            &NEVER_CANCELED,
        )
        .unwrap()
    };
    let first = section(&play);
    assert!(first.removed_by.contains(&Some(0)));
    let mut repeated = stroke;
    repeated.op = Some(1);
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(16_385, repeated);
    let clock = play.motion.moves.len() as f64;
    let native_window = window(BOX, CENTER, [0.75, 0.75, 0.], 1.5).unwrap();
    assert!(
        play.sweep_window(
            native_window,
            clock as usize,
            &mut InspectionBudget::default(),
            &NEVER_CANCELED,
        )
        .unwrap()
        .sweep_count()
            > 16_384
    );
    let result = section(&play);
    assert_eq!(result.stock, first.stock);
    assert_eq!(result.removed_by, first.removed_by);
    assert_eq!(result.target, first.target);
    assert_eq!(result.pitch_mm, first.pitch_mm);

    Arc::make_mut(&mut play.motion)
        .moves
        .resize(40_000, repeated);
    let Err(ReplayError::Failed(finding)) =
        play.inspect_stock(SectionPlane::Xy, CENTER, 1.5, 40_000., &NEVER_CANCELED)
    else {
        panic!("narrow spans still consume compiled record space");
    };
    assert!(
        finding
            .detail
            .as_deref()
            .unwrap()
            .contains("compiled paths")
    );
}

#[test]
fn disjoint_plane_has_no_stock_but_still_samples_the_target() {
    let shape = StockShape::Box {
        min: [-1., -1., -0.5],
        max: [1., 1., -0.125],
    };
    let mut play = playback_on(shape, vec![pass(0, [-1., 0.], [1., 0.])]);
    let first_move = play.motion.moves[0];
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(16_385, first_move);
    let clock = play.motion.moves.len() as f64;
    let upper_boundary = [0., 0., -0.125];
    let section = play
        .inspect_stock(
            SectionPlane::Xy,
            upper_boundary,
            0.5,
            clock,
            &NEVER_CANCELED,
        )
        .unwrap();
    assert!(section.stock.iter().all(|&sample| sample == 0));
    assert!(section.removed_by.iter().all(Option::is_none));
    assert!(section.target.contains(&1));
    assert!(section.target.contains(&0));
    assert!(
        section
            .pitch_mm
            .iter()
            .all(|&pitch| pitch <= 0.5 / CELLS as f64)
    );
    let last_inside = [0., 0., -0.126];
    let Err(ReplayError::Failed(finding)) =
        play.inspect_stock(SectionPlane::Xy, last_inside, 0.5, clock, &NEVER_CANCELED)
    else {
        panic!("the neighboring interior plane still needs stock replay");
    };
    assert!(finding.detail.as_deref().unwrap().contains("sweep budget"));
}

#[test]
fn region_distinguishes_an_off_centre_web_from_joint_clearance() {
    // Both sides of the rectangle and its centre are inside cuts, even
    // when a 1 µm positive-width strip survives between them.
    let read = |gap: f64, reverse: bool| {
        let mut rows = [-1., 1.].map(|sign| {
            let x = 0.137311 + sign * (0.5 + gap / 2.);
            pass(0, [x, -2.], [x, 2.])
        });
        if reverse {
            rows.reverse();
        }
        let play = playback(rows.to_vec());
        play.inspect_region(
            [-0.4, -0.25, -0.125],
            [0.4, 0.25, -0.125],
            2.,
            &NEVER_CANCELED,
        )
        .unwrap()
    };
    for reverse in [false, true] {
        assert_eq!(read(-0.05, reverse), StockRegion::Covered);
        let StockRegion::InteriorPoint([x, y, z]) = read(0.001, reverse) else {
            panic!("missed thin strip")
        };
        assert!((x - 0.137311).abs() < 0.0005 && y.abs() <= 0.25 && z == -0.125);
        assert!(matches!(read(0., reverse), StockRegion::Unresolved(_)));
    }
}

#[test]
fn region_uses_active_motion_and_rechecks_after_replacement_and_cancel() {
    let original = pass(0, [-2., 0.], [2., 0.]);
    let mut play = playback(vec![original]);
    let lo = [0.20, -0.02, -0.14];
    let hi = [0.25, 0.02, -0.11];
    let at = |play: &Playback, clock| play.inspect_region(lo, hi, clock, &NEVER_CANCELED).unwrap();
    assert!(matches!(at(&play, 0.4), StockRegion::InteriorPoint(_)));
    assert_eq!(at(&play, 0.5), StockRegion::Covered);
    assert!(matches!(
        play.inspect_region(lo, hi, 0.5, &AtomicBool::new(true)),
        Err(ReplayError::Canceled)
    ));
    Arc::make_mut(&mut play.motion).moves[0] = pass(1, [-2., 0.], [2., 0.]);
    assert!(matches!(at(&play, 0.5), StockRegion::InteriorPoint(_)));
    Arc::make_mut(&mut play.motion).moves[0] = original;
    assert_eq!(at(&play, 0.5), at(&playback(vec![original]), 0.5));
    let mut rapid = original;
    rapid.kind = MoveKind::Rapid;
    Arc::make_mut(&mut play.motion).moves[0] = rapid;
    assert_eq!(
        at(&play, 1.),
        StockRegion::Unresolved(RegionUncertainty::Motion)
    );
}

#[test]
fn region_preserves_the_arc_and_the_inset_on_the_floor() {
    let mut arc = pass(1, [0.5, -0.5], [-0.5, -0.5]);
    arc.kind = MoveKind::Arc {
        center: [0., -0.5, -0.1875],
        normal: [0., 0., 1.],
        sweep: PI,
    };
    let play = playback(vec![arc]);
    let read = |y, z, t| {
        play.inspect_region(
            [-0.01, y - 0.01, z],
            [0.01, y + 0.01, z],
            t,
            &NEVER_CANCELED,
        )
        .unwrap()
    };
    assert!(matches!(
        read(0., -0.125, 0.1),
        StockRegion::InteriorPoint(_)
    ));
    assert_eq!(read(0., -0.125, 0.5), StockRegion::Covered);
    assert!(matches!(
        read(-0.5, -0.125, 1.),
        StockRegion::InteriorPoint(_)
    ));
    assert!(matches!(read(0., -0.1875, 1.), StockRegion::Unresolved(_)));
}

#[test]
fn region_uses_the_original_stock_and_prior_cuts_on_a_remount() {
    let previous = Arc::new(playback(vec![pass(0, [-2., 0.], [2., 0.])]));
    let mut play = playback(vec![pass(1, [3., 3.], [4., 4.])]);
    // Old Z = new X - 2. Old X = -new Z.
    play.inspection = Source::remount(
        &previous,
        [
            0., 0., -1., 0., 0., 1., 0., 0., 1., 0., 0., -2., 0., 0., 0., 1.,
        ],
    );
    play.transferred = true;
    let read = |x| {
        play.inspect_region([x, -0.1, -0.1], [x, 0.1, 0.1], 0., &NEVER_CANCELED)
            .unwrap()
    };
    assert_eq!(read(1.875), StockRegion::Covered);
    assert!(matches!(read(1.6), StockRegion::InteriorPoint(_)));
    assert_eq!(read(2.1), StockRegion::OutsideBlank);
    drop(previous);
    assert_eq!(
        read(1.875),
        StockRegion::Unresolved(RegionUncertainty::History)
    );
}

#[test]
fn region_refuses_missing_motion_and_exhausted_work_without_polluting_a_retry() {
    let mut play = playback(vec![pass(0, [-2., 0.], [2., 0.])]);
    let read = |play: &Playback, t| {
        play.inspect_region([-0.1, -0.1, -0.125], [0.1, 0.1, -0.125], t, &NEVER_CANCELED)
            .unwrap()
    };
    play.inspection_complete = false;
    assert_eq!(
        read(&play, 1.),
        StockRegion::Unresolved(RegionUncertainty::History)
    );
    play.inspection_complete = true;
    let first_move = play.motion.moves[0];
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(16_385, first_move);
    // Repeated assemblies now fit at this length. Exceed the same
    // 4 MiB budget with a longer history and retry the original prefix.
    assert_eq!(read(&play, 16_385.), StockRegion::Covered);
    Arc::make_mut(&mut play.motion)
        .moves
        .resize(32_769, first_move);
    assert_eq!(
        read(&play, 32_769.),
        StockRegion::Unresolved(RegionUncertainty::Budget)
    );
    assert_eq!(read(&play, 1.), StockRegion::Covered);
    assert!(
        play.inspect_region(CENTER, CENTER, 1., &NEVER_CANCELED)
            .is_err()
    );
    assert!(
        play.inspect_region([f64::NAN, 0., 0.], [1.; 3], 1., &NEVER_CANCELED)
            .is_err()
    );
}

#[test]
fn region_resolves_a_diagonal_seam_after_an_unrelated_stroke() {
    // Transverse coordinate is (-3x + 4y)/5. Both strips span the entire
    // square longitudinally. Their common width is 0.0002 mm.
    let rows = [-0.4999, 0.4999].map(|offset| {
        let at = |t| [0.8 * t - 0.6 * offset, 0.6 * t + 0.8 * offset];
        pass(0, at(-2.), at(2.))
    });
    let play = playback(vec![rows[0], rows[1], pass(1, [2., 3.], [3., 2.])]);
    let read = |t| {
        play.inspect_region([-0.5, -0.5, -0.125], [0.5, 0.5, -0.125], t, &NEVER_CANCELED)
            .unwrap()
    };
    assert!(matches!(read(1.), StockRegion::InteriorPoint(_)));
    assert_eq!(read(2.), StockRegion::Covered);
    assert_eq!(read(3.), StockRegion::Covered);
}

#[test]
fn region_checks_the_actual_bar_and_keeps_boundary_contact_distinct() {
    let shape = StockShape::Cylinder {
        start: [0., 0., -0.5],
        end: [0., 0., 0.5],
        radius: 0.5,
    };
    let play = playback_on(shape, vec![pass(1, [2., 3.], [3., 2.])]);
    let read = |x, y| {
        play.inspect_region([x, y, -0.1], [x, y + 0.01, 0.1], 1., &NEVER_CANCELED)
            .unwrap()
    };
    // Outside the round stock but everywhere inside its bounding box.
    assert_eq!(read(0.45, 0.45), StockRegion::OutsideBlank);
    assert_eq!(
        read(0.5, 0.),
        StockRegion::Unresolved(RegionUncertainty::Boundary)
    );
    assert!(matches!(read(0.49, 0.), StockRegion::InteriorPoint(_)));
}
