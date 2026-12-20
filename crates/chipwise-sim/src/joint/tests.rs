use std::collections::BTreeMap;

use chipwise_gcode::contract::MachineConfig;
use chipwise_kinematics::{IDENTITY, Xyz};

use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::tool::Component;

use crate::{
    motion::{MoveKind, MoveSemantic, MoveSource, decode},
    verdict::RegionKind,
};

/// The playback volume's class code for stock a non-cutting move reached.
const COLLISION: u8 = 4;

const SHAPE: StockShape = StockShape::Box {
    min: [0.0; 3],
    max: [6.0, 4.0, 4.0],
};

fn tools() -> BTreeMap<u32, Tool> {
    BTreeMap::from([(
        1,
        Tool::from_shape(1, CutterShape::Flat { diameter: 1.0 }, 6.0, 6.0, 1.0, &[]).unwrap(),
    )])
}

fn target_with_internal_cavity() -> PartMesh {
    target_with_cavity_from(2.0)
}

fn target_with_cavity_from(min_x: f64) -> PartMesh {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for (shell, (lo, hi)) in [
        ([0.0; 3], [6.0, 4.0, 4.0]),
        ([min_x, 1.0, 1.0], [4.0, 3.0, 3.0]),
    ]
    .into_iter()
    .enumerate()
    {
        positions.extend((0..8).map(|bits| {
            std::array::from_fn(|axis| {
                if bits & (1 << axis) == 0 {
                    lo[axis]
                } else {
                    hi[axis]
                }
            })
        }));
        for (index, mut triangle) in [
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
        ]
        .into_iter()
        .enumerate()
        {
            if shell == 1 {
                triangle.swap(1, 2);
            }
            triangles.push(triangle.map(|vertex| vertex + 8 * shell as u32));
            faces.push(6 * shell + index / 2);
        }
    }
    PartMesh::with_face_ids(positions, triangles, faces).unwrap()
}

#[test]
fn analytic_slot_is_continuous_and_inherits_across_a_flip() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [1.0, 4.0, 4.0],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    let motion = decode(
        "G90 G94\nG1 Z3 F120\nG1 X7\nM2\n",
        &config,
        &machine,
        &[],
        None,
    );
    let tools =
        [Tool::from_shape(1, CutterShape::Flat { diameter: 2.0 }, 3.0, 4.0, 2.0, &[]).unwrap()];
    let shape = StockShape::Box {
        min: [0.0; 3],
        max: [8.0, 8.0, 4.0],
    };
    let settings = Settings {
        spacing: Some(0.1),
        ..Settings::default()
    };
    let first = simulate(&machine, &motion.moves, shape, &tools, None, settings).unwrap();
    let analytical = (8.0 * 8.0 * 4.0) - 12.0 - std::f64::consts::PI;
    assert!((first.summary.remaining_mm3 - analytical).abs() < 0.04);
    let removed = first.removed_volume_by_line();
    assert_eq!(removed.keys().copied().collect::<Vec<_>>(), [2, 3]);
    assert!((removed[&2] - std::f64::consts::PI).abs() < 0.04);
    assert!((removed[&3] - 12.0).abs() < 0.04);
    // An unposted path can have one line for many operations. A subsequent
    // pass through the same slot must not claim the original cut again.
    let mut recut = motion.moves.clone();
    let mut back = recut[1].clone();
    std::mem::swap(&mut back.from, &mut back.to);
    back.t0 = recut[1].t1;
    back.t1 += recut[1].t1 - recut[1].t0;
    recut.push(back);
    for (movement, op) in recut.iter_mut().zip([8, 3, 9]) {
        movement.line = 0;
        movement.op = Some(op);
    }
    let repeated = simulate(&machine, &recut, shape, &tools, None, settings).unwrap();
    let by_op = repeated.removed_volume_by_operation();
    assert_eq!(by_op[&8], removed[&2]);
    assert_eq!(by_op[&3], removed[&3]);
    assert_eq!(by_op[&9], 0.);
    let witness = [4.0, 4.0, 3.5];
    assert!(first.contains(witness, 0.0));
    assert!(!first.contains(witness, motion.total));
    let mut flip = IDENTITY;
    flip[5] = -1.0;
    flip[7] = 8.0;
    flip[10] = -1.0;
    flip[11] = 4.0;
    let transfer = StockTransfer::new(&first, flip).unwrap();
    let second =
        simulate_with_transfer(&machine, &[], shape, &[], None, settings, Some(transfer)).unwrap();
    assert!((first.summary.remaining_mm3 - second.summary.remaining_mm3).abs() < 1e-9);
    assert!(!second.contains([4.0, 4.0, 0.5], 0.0));
    assert!(second.removed_volume_by_operation().is_empty());
    assert!(second.contains([4.0, 4.0, 3.5], 0.0));
}

/// Rotate and translate a milled slot. The old slot must still be empty,
/// and the extra corners of the new axis-aligned envelope must be air.
#[test]
fn oblique_remount_inherits_the_cut_and_clips_the_blank() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [1., 2., 4.],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    let motion = decode(
        "G90 G94\nG1 Z3 F120\nG1 X5\nM2\n",
        &config,
        &machine,
        &[],
        None,
    );
    let tools = [Tool::from_shape(1, CutterShape::Flat { diameter: 2. }, 3., 4., 2., &[]).unwrap()];
    let settings = Settings {
        spacing: Some(0.1),
        ..Default::default()
    };
    let first = simulate(&machine, &motion.moves, SHAPE, &tools, None, settings).unwrap();
    for angle in [0.61_f64, -2.32] {
        let (s, c) = chipwise_trig::sin_cos(angle);
        let transform = [c, -s, 0., 3., s, c, 0., 2., 0., 0., 1., 3., 0., 0., 0., 1.];
        let transfer = StockTransfer::new(&first, transform).unwrap();
        let second =
            simulate_with_transfer(&machine, &[], SHAPE, &[], None, settings, Some(transfer))
                .unwrap();
        assert!(!second.contains([0., 0., 0.5], 0.));
        assert!(second.contains([0., 0., -0.5], 0.));
        assert!(second.contains([1.5 * s, 1.5 * c, 0.5], 0.));
        assert!(!second.contains([3., 3., -1.], 0.));
        assert!((first.summary.remaining_mm3 - second.summary.remaining_mm3).abs() < 0.8);
    }
    let mut shear = IDENTITY;
    shear[1] = 0.1;
    assert!(StockTransfer::new(&first, shear).is_none());
}

/// A view plays a stock that was swept and not judged. Its volume is the
/// judged simulation's: the same bytes where both class voxels at their own
/// centres, and the same classes where the judged one reads its cells.
#[test]
fn a_stock_swept_for_a_view_shows_the_judged_volume() {
    use chipwise_dexel::stock::{AIR, LEFTOVER, STOCK};

    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [1.0, 4.0, 4.0],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    // A slot 2 wide and 1 deep along X, through a blank 8 by 8 by 4.
    let motion = decode(
        "G90 G94\nG1 Z3 F120\nG1 X7\nM2\n",
        &config,
        &machine,
        &[],
        None,
    );
    let tools =
        [Tool::from_shape(1, CutterShape::Flat { diameter: 2.0 }, 3.0, 4.0, 2.0, &[]).unwrap()];
    let shape = StockShape::Box {
        min: [0.0; 3],
        max: [8.0, 8.0, 4.0],
    };
    // The part is the blank's lower 2.5: the top 1.5 is to come off.
    let corners = (0..8)
        .map(|bits| {
            [
                (bits & 1) as f64 * 8.0,
                ((bits >> 1) & 1) as f64 * 8.0,
                ((bits >> 2) & 1) as f64 * 2.5,
            ]
        })
        .collect();
    let triangles = vec![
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
    ];
    let part = PartMesh::new(corners, triangles).unwrap();
    let settings = Settings {
        spacing: Some(0.1),
        finish_tolerance: 0.01,
    };
    let judged = simulate(
        &machine,
        &motion.moves,
        shape,
        &tools,
        Some(&part),
        settings,
    )
    .unwrap();
    let swept = sweep_with_transfer_and_removal_until(
        &machine,
        &motion.moves,
        shape,
        &tools,
        Some(&part),
        settings,
        None,
        None,
        &NEVER_CANCELED,
    )
    .unwrap();
    let analytical = (8.0 * 8.0 * 4.0) - 12.0 - std::f64::consts::PI;
    assert!((swept.remaining_mm3() - analytical).abs() < 0.04);
    assert_eq!(swept.remaining_mm3(), judged.summary.remaining_mm3);
    assert!(
        judged.summary.leftover_max_mm > 1.0,
        "the judged one measured it"
    );

    // Coarser than the stock's own grid, both class each voxel at its centre.
    let coarse = swept
        .volume_until(40, motion.total, &NEVER_CANCELED)
        .unwrap();
    assert_ne!(coarse.spec.dims, swept.grid().dims);
    assert!(coarse.bytes == judged.volume(40, motion.total).bytes);

    // On the stock's own grid the judged one reads its cells; the swept one
    // has none and still classes every voxel against the part.
    let native = swept
        .volume_until(80, motion.total, &NEVER_CANCELED)
        .unwrap();
    let [nx, ny, nz] = native.spec.dims;
    assert_eq!([nx, ny, nz], swept.grid().dims);
    let count = nx * ny * nz;
    let judged_native = judged.volume(80, motion.total);
    assert!(native.bytes[3 * count..] == judged_native.bytes[3 * count..]);
    let voxel = |[x, y, z]: [f64; 3]| {
        let index = (x * 10.0) as usize + nx * ((y * 10.0) as usize + ny * (z * 10.0) as usize);
        let time = u16::from_le_bytes([native.bytes[2 * index], native.bytes[2 * index + 1]]);
        (time, native.bytes[3 * count + index])
    };
    // In the slot: cut, during the program.
    let (cut_at, class) = voxel([4.05, 4.05, 3.55]);
    assert!((1..65535).contains(&cut_at));
    assert_eq!(class, AIR);
    // Beside the slot, above the part: stock that should not be there.
    assert_eq!(voxel([4.05, 1.05, 3.55]), (65535, LEFTOVER));
    // Inside the part.
    assert_eq!(voxel([4.05, 4.05, 1.05]), (65535, STOCK));
}

#[test]
fn an_upward_feed_cannot_hide_earlier_holder_contact() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [2.0, 2.0, -3.0],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    let motion = decode("G90 G94\nG1 Z3 F120\nM2\n", &config, &machine, &[], None);
    let tools = [Tool::from_shape(
        1,
        CutterShape::Flat { diameter: 2.0 },
        1.0,
        3.0,
        2.0,
        &[(2.0, 1.0)],
    )
    .unwrap()];
    let shape = StockShape::Box {
        min: [0.0; 3],
        max: [4.0, 4.0, 1.0],
    };
    let simulation = simulate(
        &machine,
        &motion.moves,
        shape,
        &tools,
        None,
        Settings::default(),
    )
    .unwrap();
    assert_eq!(simulation.collisions.len(), 1);
    let collision = &simulation.collisions[0];
    assert_eq!(collision.component, Component::Holder);
    assert_eq!(collision.line, 2);
    assert!(collision.t < 1e-10);
    assert!((collision.volume_mm3 - std::f64::consts::PI).abs() < 0.06);
}

#[test]
fn planner_source_follows_noncutting_and_gouge_witnesses() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let part = target_with_internal_cavity();
    let mut tool = tools().remove(&1).unwrap();
    tool.number = 42;
    let mut movement = JointMove::new(
        MoveKind::Linear,
        [0., 2., 2., 0., 0., 0.],
        [6., 2., 2., 0., 0., 0.],
        0.,
        2.,
    );
    movement.tool = Some(0);
    movement.op = Some(3);
    movement.line = 19;
    let source = MoveSource { span: 7, index: 11 };
    movement.source = Some(source);
    let sweep = |movement| {
        simulate(
            &machine,
            &[movement],
            SHAPE,
            std::slice::from_ref(&tool),
            Some(&part),
            Settings::default(),
        )
        .unwrap()
    };

    let mut rapid = movement;
    rapid.kind = MoveKind::Rapid;
    let expected = sweep(rapid);
    for semantic in [
        MoveSemantic::Rapid,
        MoveSemantic::Link,
        MoveSemantic::Retract,
    ] {
        movement.semantic = Some(semantic);
        let result = sweep(movement);
        assert_eq!(result.collisions.len(), 1);
        let witness = &result.collisions[0];
        assert_eq!(witness.component, Component::Cutter);
        assert_eq!(
            (witness.line, witness.op, witness.source),
            (19, Some(3), Some(source))
        );
        assert_eq!(
            serde_json::to_value(witness).unwrap()["source"],
            serde_json::json!({"span":7,"index":11})
        );
        assert_eq!(
            serde_json::to_value(&result.regions).unwrap(),
            serde_json::to_value(&expected.regions).unwrap()
        );
        let volume = result.volume(32, 2.);
        let n = volume.spec.dims.iter().product::<usize>();
        assert!(volume.bytes[3 * n..].contains(&COLLISION));
    }

    movement.semantic = Some(MoveSemantic::Cut);
    let result = sweep(movement);
    assert!(result.collisions.is_empty());
    let witness = result
        .regions
        .iter()
        .find(|region| region.kind == RegionKind::Gouge)
        .unwrap();
    assert_eq!(
        (witness.line, witness.op, witness.source),
        (19, Some(3), Some(source))
    );
    movement.source = None;
    let result = sweep(movement);
    let witness = result
        .regions
        .iter()
        .find(|region| region.kind == RegionKind::Gouge)
        .unwrap();
    assert!(
        serde_json::to_value(witness)
            .unwrap()
            .get("source")
            .is_none()
    );
}

#[test]
fn stale_joint_replay_observes_cancellation() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let stopped = AtomicBool::new(true);
    let canceled = simulate_with_transfer_until(
        &machine,
        &[],
        SHAPE,
        &[],
        None,
        Settings::default(),
        None,
        &stopped,
    );
    assert!(matches!(canceled, Err(message) if message.contains("canceled")));
}

mod tiles;

#[test]
fn local_pruning_matches_unpruned_indexed_and_moving_rotary_playback() {
    let model = chipwise_kinematics::profiles::named("xyza-table").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let pose = machine.forward([3.3, 0., 24., 45., 0., 0.]);
    let point = add(pose.tip, chipwise_geom::array::scale(pose.axis, 0.2));
    let fixed = |x, height| [x, point[1], point[2] + height, 0., 0., 0.];
    let around = |x, angle| [x, 0., 24., angle, 0., 0.];
    let moves = [
        (MoveKind::Rapid, around(80., 0.), around(80., 1080.)),
        (MoveKind::Linear, fixed(2.55, -0.1), fixed(2.70, -0.1)),
        (MoveKind::Linear, around(3.3, 0.), around(3.3, 90.)),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, from, to))| {
        let mut m = JointMove::new(kind, from, to, i as f64, (i + 1) as f64);
        m.tool = Some(0);
        m.op = Some(i);
        m.line = 10 + i;
        m
    })
    .collect::<Vec<_>>();
    let tools = [Tool::from_shape(
        1,
        CutterShape::Flat { diameter: 0.4 },
        2.,
        6.,
        2.,
        &[(10., 30.)],
    )
    .unwrap()];
    let shape = StockShape::Box {
        min: [0., -6., 14.],
        max: [8., 6., 26.],
    };
    let make_window = || {
        StockWindow::new(
            shape,
            [2.4, point[1] - 0.16, point[2] - 0.16],
            [3.6, point[1] + 0.16, point[2] + 0.16],
            0.0125,
        )
        .unwrap()
    };

    let reference = make_window()
        .sweep(
            ReplayInput::Machine(
                &Joints {
                    machine: machine.as_ref(),
                    moves: &moves,
                },
                &tools,
            ),
            &NEVER_CANCELED,
        )
        .unwrap();
    let local = sweep_inspection_until(
        machine.as_ref(),
        &moves,
        make_window(),
        &tools,
        &NEVER_CANCELED,
    )
    .unwrap();
    let surface = sweep_inspection_with_budget_until(
        machine.as_ref(),
        &moves,
        make_window(),
        &tools,
        &mut InspectionBudget::surface(),
        &NEVER_CANCELED,
    )
    .unwrap();
    assert_eq!(
        local.remaining_mm3().to_bits(),
        reference.remaining_mm3().to_bits()
    );
    for x in [2.6, 2.96, 3.3] {
        let sample = [x, point[1], point[2]];
        for i in 0..=120 {
            let clock = i as f64 / 40.;
            assert_eq!(
                local.contains(sample, clock),
                reference.contains(sample, clock),
                "{sample:?} at {clock}"
            );
        }
    }
    assert!(local.contains([2.6, point[1], point[2]], 0.99));
    assert!(!local.contains([2.6, point[1], point[2]], 2.));
    assert!(local.contains(point, 2.));
    assert!(!local.contains(point, 3.));
    assert!(local.contains([2.96, point[1], point[2]], 3.));
    // At positions comfortably clear of a boundary, the bounded chord
    // surface probe agrees through both kinds of cut including fractional
    // rotary playback. The stock between the tracks remains.
    for (sample, times) in [
        ([2.6, point[1], point[2]], [0.99, 1.95]),
        ([2.96, point[1], point[2]], [2.25, 2.75]),
        (point, [2.25, 2.75]),
    ] {
        for clock in times {
            assert_eq!(
                surface.contains(sample, clock),
                reference.contains(sample, clock)
            );
        }
    }
}

/// A table turn of a short cutter on a long holder: each layer is cut into
/// as many pieces as its own reach needs, so the replay holds far fewer
/// sweeps than one piece count for every layer, and cuts the same stock as
/// the turn programmed one degree at a time (#362).
#[test]
fn a_turn_sweeps_each_layer_only_as_finely_as_its_reach() {
    let model = chipwise_kinematics::profiles::named("xyza-table").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let config = MachineConfig {
        // The tip 4 mm above the A axis, which is 20 mm above the origin.
        initial_machine_xyz: [3.0, 0.0, 24.0],
        initial_tool: Some(1),
        rotary_a: Some(chipwise_gcode::contract::RotaryAxis::default()),
        ..MachineConfig::default()
    };
    let tools = [Tool::from_shape(
        1,
        CutterShape::Flat { diameter: 2.0 },
        2.0,
        6.0,
        2.0,
        &[(10.0, 30.0)],
    )
    .unwrap()];
    // Stock within 5.7 mm of the axis: the shank, 6 mm out, never meets it.
    let shape = StockShape::Box {
        min: [0.0, -4.0, 16.0],
        max: [6.0, 4.0, 24.0],
    };
    let sweep = |program: &str| {
        let motion = decode(program, &config, machine.as_ref(), &[], None);
        assert!(motion.findings.is_empty(), "{:?}", motion.findings);
        let (swept, collisions) = sweep_joints(
            machine.as_ref(),
            &motion.moves,
            shape,
            &tools,
            Settings::default(),
            None,
            &NEVER_CANCELED,
            None,
        )
        .unwrap();
        assert!(collisions.is_empty(), "{collisions:?}");
        (swept, motion.moves)
    };
    let (turn, moves) = sweep("G90 G93\nG1 A90 F6\nM2\n");
    let steps: String = (1..=90).map(|a| format!("G1 A{a} F600\n")).collect();
    let (dense, _) = sweep(&format!("G90 G93\n{steps}M2\n"));
    let blank = 6.0 * 8.0 * 8.0;
    assert!(turn.remaining_mm3() < blank - 1.0);
    let error = (turn.remaining_mm3() - dense.remaining_mm3()).abs();
    assert!(
        error < 0.01 * blank,
        "{} vs {}",
        turn.remaining_mm3(),
        dense.remaining_mm3()
    );
    // One piece count from the holder's reach for every layer.
    let spacing = turn.grid().pitch.into_iter().reduce(f64::min).unwrap();
    let layers = tools[0].layer_reaches().unwrap();
    let reach = layers.iter().copied().reduce(f64::max).unwrap();
    let pieces = moves[0]
        .samples_with_extent_until(machine.as_ref(), spacing, reach, &NEVER_CANCELED)
        .unwrap()
        .len()
        - 1;
    assert!(
        3 * turn.sweep_count() < pieces * layers.len(),
        "{} sweeps, {pieces} pieces of {} layers",
        turn.sweep_count(),
        layers.len()
    );
}

#[test]
fn a_long_tilting_flute_keeps_clear_stock_and_attributes_real_contact() {
    use chipwise_dexel::stock::Material;

    let model = chipwise_kinematics::profiles::named("xyzbc-head-head").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let tools =
        [Tool::from_shape(1, CutterShape::Flat { diameter: 4.0 }, 72.0, 74.0, 4.0, &[]).unwrap()];
    let angle = 0.001_f64.to_degrees();
    let at = |x, b| [x, 0.0, 0.0, 0.0, b, 0.0];
    let cut = |from, to, t0, t1, line, index| {
        let mut movement = JointMove::new_tcp(MoveKind::Linear, from, to, t0, t1);
        movement.tool = Some(0);
        movement.op = Some(2);
        movement.line = line;
        movement.source = Some(MoveSource { span: 5, index });
        movement
    };
    let sweep = |moves: &[JointMove], point: [f64; 3]| {
        let shape = StockShape::Box {
            min: point.map(|x| x - 0.11),
            max: point.map(|x| x + 0.11),
        };
        let (stock, collisions) = sweep_joints(
            machine.as_ref(),
            moves,
            shape,
            &tools,
            Settings {
                spacing: Some(0.22),
                ..Settings::default()
            },
            None,
            &NEVER_CANCELED,
            None,
        )
        .unwrap();
        assert!(collisions.is_empty());
        assert_eq!(stock.grid().dims, [1, 1, 1]);
        stock
    };

    // At z=60 the x-axis section of this cylinder has a right-hand
    // boundary at tip_x + 60*tan(B) + 2/cos(B). It increases from
    // 2.060001 to 2.10 even while the tool tilts away from the witness.
    let clear = [2.11, 0.0, 60.0];
    let away = cut(at(0.0, angle), at(0.1, 0.0), 2.0, 4.0, 12, 0);
    let following = cut(at(0.1, 0.0), at(0.12, 0.0), 4.0, 6.0, 13, 1);
    let stock = sweep(&[away, following], clear);
    let witness = stock.grid().point([0; 3]);
    assert!(matches!(stock.material_at(witness, 4.0), Material::Stock));
    let Material::Removed { source, point } = stock.material_at(witness, 6.0) else {
        panic!("the adjacent constant-axis move must cut the witness");
    };
    let removal = stock.removal(source);
    assert_eq!(
        (removal.move_index(), removal.line(), removal.op()),
        (1, 13, Some(2))
    );
    assert_eq!(removal.source(), Some(MoveSource { span: 5, index: 1 }));
    assert!((removal.time_at(point) - 5.0).abs() < 1e-9);

    // With travel and tilt in the same direction, the right boundary
    // now reaches 2.160001. Its 0.0005 mm final penetration is real.
    let hit = [2.1595, 0.0, 60.0];
    for (start, end) in [(2.0, 4.0), (20.0, 30.0)] {
        let toward = cut(at(0.0, 0.0), at(0.1, angle), start, end, 21, 2);
        let stock = sweep(&[toward], hit);
        let witness = stock.grid().point([0; 3]);
        assert!(matches!(
            stock.material_at(witness, start + 0.99 * (end - start)),
            Material::Stock
        ));
        let Material::Removed { source, point } = stock.material_at(witness, end) else {
            panic!("the rotating cutting endpoint must reach the witness");
        };
        let removal = stock.removal(source);
        assert_eq!(
            (removal.move_index(), removal.line(), removal.op()),
            (0, 21, Some(2))
        );
        assert_eq!(removal.source(), Some(MoveSource { span: 5, index: 2 }));
        assert!((start + 0.99 * (end - start)..=end).contains(&removal.time_at(point)));
    }
}

#[test]
fn rotary_interpolation_is_independent_of_sweep_cache_opt_in() {
    use chipwise_kinematics::{Error, InverseSolutions, Joint, Joints as Axes, Pose, Transform};
    use chipwise_tools::RotaryAxis;

    struct Adapter<'a> {
        inner: &'a dyn Kinematics,
        rigid: bool,
        cached: bool,
    }
    impl Kinematics for Adapter<'_> {
        fn follows_rigid_chain(&self) -> bool {
            self.rigid
        }
        fn sweep_family(&self) -> Option<&'static str> {
            self.cached.then_some("test-adapter")
        }
        fn kind(&self) -> &'static str {
            self.inner.kind()
        }
        fn joints(&self) -> &[Joint] {
            self.inner.joints()
        }
        fn work_from_part(&self) -> Transform {
            self.inner.work_from_part()
        }
        fn rotary(&self) -> &[RotaryAxis] {
            self.inner.rotary()
        }
        fn forward(&self, joints: Axes) -> Pose {
            self.inner.forward(joints)
        }
        fn forward_with_gauge(&self, joints: Axes, gauge: f64) -> Pose {
            self.inner.forward_with_gauge(joints, gauge)
        }
        fn inverse(&self, pose: Pose, near: Axes) -> Result<InverseSolutions, Error> {
            self.inner.inverse(pose, near)
        }
    }
    let model = chipwise_kinematics::profiles::named("xyza-table").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let mut adapter = Adapter {
        inner: machine.as_ref(),
        rigid: true,
        cached: false,
    };
    let motion = JointMove::new(
        MoveKind::Linear,
        [2., 10., 4., 30., 0., 0.],
        [3., 10., 4., 65., 0., 0.],
        0.,
        1.,
    );
    let key = |machine: &dyn Kinematics| {
        Joints {
            machine,
            moves: std::slice::from_ref(&motion),
        }
        .sweep_key()
    };
    let error = |machine: &dyn Kinematics| motion.sampled_layer_error(machine, 40., [0., 0.01]);
    let fractions = |machine: &dyn Kinematics| {
        motion
            .samples_for_replay(machine, 1., 40., 0.0001, &NEVER_CANCELED)
            .unwrap()
            .into_iter()
            .map(|sample| sample.f)
            .collect::<Vec<_>>()
    };
    let expected = error(machine.as_ref());
    let expected_fractions = fractions(machine.as_ref());
    assert!(expected > 0.);
    assert_eq!(key(&adapter), None);
    assert_eq!(error(&adapter), expected);
    assert_eq!(fractions(&adapter), expected_fractions);
    adapter.cached = true;
    assert_eq!(error(&adapter), expected);
    assert_eq!(fractions(&adapter), expected_fractions);
    let bounded = key(&adapter).unwrap();
    // A shared family must not alias two different interpolation policies.
    adapter.rigid = false;
    assert_eq!(error(&adapter), 0.);
    assert!(fractions(&adapter).len() < expected_fractions.len());
    assert_ne!(key(&adapter).unwrap(), bounded);
}

#[test]
fn replay_bounds_the_actual_compound_rotary_interpolant() {
    use chipwise_geom::array::{cross, dot, norm, normalize, rotate};

    let model = chipwise_kinematics::profiles::named("xyzbc-head-head").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let from = [10.0, 0.0, 3.0, 0.0, 10.0, 15.0];
    let to = [0.0, 10.0, 4.0, 0.0, 45.0, 50.0];
    let motion = JointMove::new_tcp(
        MoveKind::Arc {
            center: [0.0, 0.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            sweep: std::f64::consts::FRAC_PI_2,
        },
        from,
        to,
        0.0,
        4.0,
    );
    let reach = 75.0;
    let limit = 0.22 / 256.0;
    let samples = motion
        .samples_for_replay(machine.as_ref(), 0.22, reach, limit, &NEVER_CANCELED)
        .unwrap();
    let mut worst = 0.0_f64;
    for pair in samples.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let bound = motion.sampled_layer_error(machine.as_ref(), reach, [a.f, b.f]);
        assert!(bound <= limit);
        let rotation_axis = cross(a.pose.axis, b.pose.axis);
        let angle = chipwise_trig::atan2(norm(rotation_axis), dot(a.pose.axis, b.pose.axis));
        for f in [0.2, 0.5, 0.8] {
            let actual = motion.pose(machine.as_ref(), a.f + f * (b.f - a.f));
            let tip = std::array::from_fn(|axis| {
                a.pose.tip[axis] + f * (b.pose.tip[axis] - a.pose.tip[axis])
            });
            let axis = rotate(a.pose.axis, normalize(rotation_axis).unwrap(), angle * f);
            let error = norm(sub(actual.tip, tip)) + reach * norm(sub(actual.axis, axis));
            worst = worst.max(error);
            assert!(error <= bound, "{error} mm exceeds {bound} mm");
        }
    }
    assert!(worst > 1e-7, "{worst} mm");

    let mut inconsistent = JointMove::new_tcp(
        MoveKind::Spline(chipwise_gcode::contract::Cubic {
            controls_work: [
                [10.0, 0.0, 3.0],
                [10.0, 3.0, 3.3],
                [3.0, 10.0, 3.7],
                [0.0, 10.01, 4.0],
            ],
        }),
        from,
        to,
        0.0,
        4.0,
    );
    inconsistent.line = 42;
    let error = inconsistent
        .samples_for_replay(machine.as_ref(), 0.22, reach, limit, &NEVER_CANCELED)
        .unwrap_err();
    assert_eq!(error.line, 42);
}
