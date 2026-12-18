use super::*;

const STOCK_SHAPE: StockShape = StockShape::Box {
    min: [0.0; 3],
    max: [4.0, 2.0, 2.0],
};
const FLOOR: f64 = 0.5;
const TOLERANCE: f64 = 0.01;
const ROUGH_LEAVE: f64 = 0.2;
const TOTAL: f64 = 10.0;
const WALL_VOXEL: [usize; 3] = [12, 8, 10];
const WALL_CENTER: Point = [1.5625, 1.0625, 1.3125];

// Open channel of width 1 mm, measured perpendicular to the side walls.
// Its section at each end is a U, with the floor retained under both passes.
fn channel(normal: [f64; 2], wall: f64) -> PartMesh {
    let positions = [0.0, 2.0]
        .into_iter()
        .flat_map(|y| {
            let low = (wall - y * normal[1]) / normal[0];
            let high = low + 1.0 / normal[0];
            [
                [0.0, y, 0.0],
                [4.0, y, 0.0],
                [4.0, y, 2.0],
                [high, y, 2.0],
                [high, y, FLOOR],
                [low, y, FLOOR],
                [low, y, 2.0],
                [0.0, y, 2.0],
            ]
        })
        .collect();
    let caps = [
        [0, 1, 4],
        [0, 4, 5],
        [1, 2, 3],
        [1, 3, 4],
        [0, 5, 6],
        [0, 6, 7],
    ];
    let mut triangles = caps.to_vec();
    triangles.extend(caps.map(|[a, b, c]| [a + 8, c + 8, b + 8]));
    for i in 0..8 {
        let j = (i + 1) % 8;
        triangles.extend([[j, i, i + 8], [j, i + 8, j + 8]]);
    }
    PartMesh::new(positions, triangles).unwrap()
}

fn playback(normal: [f64; 2], wall: f64, leave: Option<f64>) -> Volume {
    let point = |y| [(wall + 0.5 - y * normal[1]) / normal[0], y, FLOOR];
    let mut moves = vec![cut([0.0, 0.0, 1.0], point(-1.0), point(3.0), 0, 1.0)];
    let tool = |id, diameter| {
        Tool::from_shape(id, CutterShape::Flat { diameter }, 6.0, 6.0, diameter, &[]).unwrap()
    };
    let mut tools = BTreeMap::from([(1, tool(1, 1.0 - 2.0 * ROUGH_LEAVE))]);
    if let Some(leave) = leave {
        let mut finish = cut([0.0, 0.0, 1.0], point(-1.0), point(3.0), 1, 6.0);
        finish.tool = Some(2);
        moves.push(finish);
        tools.insert(2, tool(2, 1.0 - 2.0 * leave));
    }
    let simulation = simulate_poses(
        &moves,
        STOCK_SHAPE,
        &tools,
        Some(&channel(normal, wall)),
        Settings {
            spacing: Some(0.2),
            finish_tolerance: TOLERANCE,
        },
    )
    .unwrap();
    assert!(simulation.collisions.is_empty());
    let volume = simulation.volume(32, TOTAL);
    assert_eq!(simulation.sampling_grid().dims, [20, 10, 10]);
    assert_eq!(volume.spec.dims, [32, 16, 16]);
    volume
}

fn sample(volume: &Volume, [x, y, z]: [usize; 3]) -> (u16, u8, u8) {
    let [nx, ny, nz] = volume.spec.dims;
    let index = x + nx * (y + ny * z);
    let count = nx * ny * nz;
    (
        u16::from_le_bytes([volume.bytes[2 * index], volume.bytes[2 * index + 1]]),
        volume.bytes[2 * count + index],
        volume.bytes[3 * count + index],
    )
}

fn check_profile(normal: [f64; 2]) {
    let center_normal = normal[0] * WALL_CENTER[0] + normal[1] * WALL_CENTER[1];
    // The output centre is 0.019 mm outside the wall and within the
    // rough allowance. The full finish and the 0.006 mm finish both
    // remove this point, while a 0.04 mm allowance really retains it.
    let wall = center_normal - 0.019;
    let rough = playback(normal, wall, None);
    assert_eq!(sample(&rough, WALL_VOXEL), (u16::MAX, 255, LEFTOVER));
    let deliberately_left = playback(normal, wall, Some(0.04));
    assert_eq!(
        sample(&deliberately_left, WALL_VOXEL),
        (u16::MAX, 255, LEFTOVER),
    );

    // Move the wall so the same voxel centre is on the target side.
    // A positive 0.04 mm skin survives beyond tolerance inside its
    // 0.125 mm box, but the centre alone cannot show it.
    let subvoxel = playback(normal, center_normal + 0.014, Some(0.04));
    assert_eq!(sample(&subvoxel, WALL_VOXEL), (u16::MAX, 255, THIN));

    // On the other side of the wall a genuine overcut must retain its
    // source. A larger cutter follows the same centreline.
    let inward = center_normal + 0.019;
    let clean = playback(normal, inward, Some(0.0));
    let overcut = playback(normal, inward, Some(-0.04));
    let (time, operation, class) = sample(&overcut, WALL_VOXEL);
    assert_ne!(sample(&clean, WALL_VOXEL).2, GOUGE);
    assert_eq!((operation, class), (1, GOUGE));
    assert!(
        (6.0..=8.0 + overcut.spec.time_scale)
            .contains(&(f64::from(time) * overcut.spec.time_scale))
    );

    // The core of the channel is removed by roughing and keeps its original
    // timestamp and operation when the finish pass overlaps it.
    let core = [16, 8, 10];
    let rough_core = sample(&rough, core);
    assert_eq!((rough_core.1, rough_core.2), (0, AIR));
    assert!(
        (1.0..=3.0 + rough.spec.time_scale)
            .contains(&(f64::from(rough_core.0) * rough.spec.time_scale))
    );

    let finished_wall = [0.0, 0.006].map(|finish_leave| {
        let finished = playback(normal, wall, Some(finish_leave));
        assert_eq!(sample(&finished, core), rough_core);
        let (time, operation, class) = sample(&finished, WALL_VOXEL);
        let seconds = f64::from(time) * finished.spec.time_scale;
        (finish_leave, time, seconds, operation, class)
    });
    assert!(
        finished_wall
            .iter()
            .all(|&(_, time, seconds, operation, class)| {
                time != u16::MAX
                    && matches!(class, AIR | THIN)
                    && (6.0..=8.0 + rough.spec.time_scale).contains(&seconds)
                    && operation == 1
            }),
        "finished wall (allowance, time code, seconds, operation, class): {finished_wall:?}",
    );
}

#[test]
fn straight_channel_clears_rough_allowance_at_finish_time() {
    check_profile([1.0, 0.0]);
}

#[test]
fn oblique_channel_clears_rough_allowance_at_finish_time() {
    check_profile([0.8, -0.6]);
}
