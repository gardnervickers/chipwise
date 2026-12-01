use chipwise_contact::{
    CandidateCull, ClearanceReport, ClearanceScene, Contact, ContactBackend, ContactError,
    GougeReport, LocateContact, LocateGrid, LocateQuery, Locator, ObstacleKind, RadialMatch,
    RadialPacket, ToolPose, clearance_batch, gouge_batch,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
    tolerance::ToleranceBudget,
};
use rayon::ThreadPoolBuilder;

fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions {
            drop_degenerate: false,
            weld_tolerance_mm: None,
        },
    )
    .unwrap()
}

struct Random(u64);
impl Random {
    fn signed(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 / (1_u64 << 53) as f64) * 2.0 - 1.0
    }

    fn vector(&mut self) -> Vec3 {
        Vec3::new(self.signed(), self.signed(), self.signed())
    }
}

fn same_bits(
    expected: &Result<LocateContact, ContactError>,
    actual: &Result<LocateContact, ContactError>,
) {
    match (expected, actual) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a, b);
            let bits = |c: &LocateContact| {
                [c.t.to_bits()]
                    .into_iter()
                    .chain(c.tip.to_array().map(f64::to_bits))
                    .chain(c.cc_point.to_array().map(f64::to_bits))
                    .chain(
                        c.cc_normal
                            .into_iter()
                            .chain(c.tool_normal)
                            .flat_map(|n| n.get().to_array().map(f64::to_bits)),
                    )
                    .collect::<Vec<_>>()
            };
            assert_eq!(bits(a), bits(b));
        }
        (Err(a), Err(b)) => same_errors(a, b),
        _ => panic!("{expected:?} != {actual:?}"),
    }
}

fn point_bits(point: Point3) -> [u64; 3] {
    point.to_array().map(f64::to_bits)
}

fn same_errors(a: &ContactError, b: &ContactError) {
    let bits = |error: &ContactError| {
        let mut values = Vec::new();
        let point = match *error {
            ContactError::NonFinite { location, .. }
            | ContactError::InvalidPushDirection { location } => location,
            ContactError::InvalidInterval {
                location,
                t_min,
                t_max,
            } => {
                values.extend([t_min.to_bits(), t_max.to_bits()]);
                Some(location)
            }
            ContactError::InvalidAllowance(allowance) => {
                values.push(allowance.to_bits());
                None
            }
            ContactError::ZeroDirection { location, .. }
            | ContactError::InvalidGrid { location, .. }
            | ContactError::InvalidGuide { location, .. }
            | ContactError::Unsupported { location, .. }
            | ContactError::StartInCollision { location, .. }
            | ContactError::Precision { location }
            | ContactError::Clearance { location, .. } => Some(location),
            _ => None,
        };
        values.extend(point.into_iter().flat_map(point_bits));
        values
    };
    same_bytes(a, b);
    assert_eq!(bits(a), bits(b));
}

fn witness_bits(contact: &Contact) -> impl Iterator<Item = u64> {
    [contact.distance.to_bits(), contact.margin.to_bits()]
        .into_iter()
        .chain(point_bits(contact.witness_part_point))
        .chain(point_bits(contact.witness_tool_point))
}

fn clearance_bits(report: &ClearanceReport) -> Vec<u64> {
    [report.min_margin.to_bits(), report.lower_bound.to_bits()]
        .into_iter()
        .chain(report.worst.iter().flat_map(witness_bits))
        .chain(report.per_obstacle.iter().flat_map(|obstacle| {
            [
                obstacle.min_margin.to_bits(),
                obstacle.lower_bound.to_bits(),
            ]
            .into_iter()
            .chain(obstacle.worst.iter().flat_map(witness_bits))
        }))
        .collect()
}

fn gouge_bits(report: &GougeReport) -> Vec<u64> {
    [report.min_distance, report.lower_bound, report.depth]
        .map(f64::to_bits)
        .into_iter()
        .chain(report.witness_part_point.into_iter().flat_map(point_bits))
        .chain(report.witness_tool_point.into_iter().flat_map(point_bits))
        .collect()
}

fn same_bytes<T: serde::Serialize>(expected: &T, actual: &T) {
    assert_eq!(
        serde_json::to_vec(expected).unwrap(),
        serde_json::to_vec(actual).unwrap()
    );
}

fn sizes() -> [usize; 9] {
    let width = ContactBackend::Simd.lanes();
    [0, 1, width - 1, width, width + 1, 63, 64, 65, 1000]
}

#[test]
fn axial_directional_grid_and_push_keep_order_errors_and_witness_bits() {
    let mut random = Random(0xa192_b814_daf3_9ad7);
    let mut vertices = vec![
        Vec3::new(-10.0, -10.0, -0.0),
        Vec3::new(10.0, -10.0, 0.0),
        Vec3::new(0.0, 10.0, -0.0),
        Vec3::new(1e-140, 0.0, 0.0),
        Vec3::new(0.0, 1e-140, 0.0),
        Vec3::ZERO,
        Vec3::new(2e140, 1e140, -5.0),
        Vec3::new(1e140, 2e140, -5.0),
        Vec3::new(1e140, 1e140, -5.0),
    ];
    let mut triangles = vec![[0, 1, 2], [0, 1, 2], [3, 4, 5], [5, 5, 5], [6, 7, 8]];
    for _ in 0..80 {
        let start = vertices.len() as u32;
        let center = random.vector() * 9.0;
        vertices.extend((0..3).map(|_| center + random.vector() * 0.8));
        triangles.push([start, start + 1, start + 2]);
    }
    let mesh = mesh(vertices, triangles);
    let bvh = Bvh::with_leaf_size(&mesh, 8).unwrap();
    let direction = Unit3::new(Vec3::new(0.7, 0.1, 1.0)).unwrap();
    let axis = Unit3::new(Vec3::new(0.0, -0.3, 1.0)).unwrap();
    let mut guides: Vec<_> = (0..1000).map(|_| random.vector() * 16.0).collect();
    guides[..6].copy_from_slice(&[
        Vec3::new(-0.0, 0.0, -0.0),
        Vec3::new(0.0, 13.0, 0.0),
        Vec3::new(40.0, 0.0, 3.0),
        Vec3::new(f64::NAN, 0.0, 0.0),
        Vec3::splat(f64::MAX),
        Vec3::new(0.0, 0.0, -0.5),
    ]);
    let queries: Vec<_> = guides
        .iter()
        .enumerate()
        .map(|(i, &guide)| {
            let axis = if i % 3 != 0 { Unit3::Z } else { axis };
            let mut query = LocateQuery::axial(guide, axis, -20.0, 20.0);
            if i % 4 >= 2 {
                query.direction = direction;
            }
            if i == 5 {
                query.axis = Unit3::Z;
                query.direction = Unit3::Z;
                query.t_max = -0.0;
            }
            if i == 6 {
                query.t_max = f64::INFINITY;
            }
            if i == 7 {
                query.t_max = -21.0;
            }
            if i == 8 {
                query.guide = Vec3::new(1e140, 1e140, 0.0);
            }
            query
        })
        .collect();
    let pools = [1, 2, 8].map(|n| ThreadPoolBuilder::new().num_threads(n).build().unwrap());
    for shape in [
        CutterShape::Flat { diameter: 6.0 },
        CutterShape::Ball { diameter: 6.0 },
        CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 1.0,
        },
        CutterShape::TaperedBall {
            ball_diameter: 6.0,
            half_angle: 0.2,
            length: 10.0,
        },
        CutterShape::Lollipop {
            diameter: 6.0,
            neck_diameter: 2.0,
        },
    ] {
        let cutter = Cutter::new(shape, 9.0).unwrap();
        let make = |backend| {
            Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing())
                .unwrap()
                .with_backend(backend)
        };
        let scalar = make(ContactBackend::Scalar);
        let simd = make(ContactBackend::Simd);
        let grid = LocateGrid {
            origin: Vec3::new(-15.0, -9.0, -0.0),
            axis,
            x_dir: Unit3::X,
            nx: 27,
            ny: 19,
            step: 0.9,
            t_min: -20.0,
            t_max: 20.0,
        };
        let expected_grid = pools[0].install(|| scalar.locate_grid(&grid).unwrap());
        for pool in &pools {
            pool.install(|| {
                let actual_grid = simd.locate_grid(&grid).unwrap();
                for (a, b) in expected_grid.iter().zip(&actual_grid) {
                    same_bits(a, b);
                }
            });
        }
        for n in sizes() {
            let expected = pools[0].install(|| scalar.locate_batch(&queries[..n]));
            let push = |locator: &Locator<'_>| {
                locator
                    .locate_push_fibres(&guides[..n], axis, Unit3::X, [-20.0, 20.0])
                    .unwrap()
            };
            let expected_push = pools[0].install(|| push(&scalar));
            for pool in &pools {
                pool.install(|| {
                    let actual = simd.locate_batch(&queries[..n]);
                    assert_eq!(actual.len(), n);
                    for (a, b) in expected.iter().zip(&actual) {
                        same_bits(a, b);
                    }
                    let actual_push = push(&simd);
                    assert_eq!(actual_push.len(), n);
                    for (a, b) in expected_push.iter().zip(&actual_push) {
                        same_bits(&a.from_max, &b.from_max);
                        same_bits(&a.from_min, &b.from_min);
                    }
                });
            }
        }
    }
}

#[test]
fn clearance_gouge_and_bounds_batches_match_scalar() {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for x in -4..4 {
        for y in -4..4 {
            let i = vertices.len() as u32;
            let p = Vec3::new(f64::from(x), f64::from(y), 0.0);
            vertices.extend([p, p + Vec3::X, p + Vec3::Y, p + Vec3::X + Vec3::Y]);
            triangles.extend([[i, i + 1, i + 2], [i + 1, i + 3, i + 2]]);
        }
    }
    let mesh = mesh(vertices, triangles);
    let [scalar, simd] = [ContactBackend::Scalar, ContactBackend::Simd].map(|backend| {
        let mut scene = ClearanceScene::with_backend(backend);
        scene.add_part("floor", &mesh, 0.0, 0.0).unwrap();
        scene
            .add_mesh("fixture", ObstacleKind::Fixture, &mesh, 0.001)
            .unwrap();
        scene
    });
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 4.0).unwrap();
    let tool = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 8.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let tilted = Unit3::new(Vec3::new(0.25, 0.75, 1.0)).unwrap();
    let mut random = Random(0xa880_f94b_996d_36ea);
    let mut poses: Vec<_> = (0..1000)
        .map(|i| ToolPose {
            tip: random.vector() * Vec3::new(6.0, 6.0, 0.025) + Vec3::Z * 0.2,
            axis: if i % 2 == 0 { Unit3::Z } else { tilted },
        })
        .collect();
    poses[0].tip = Vec3::new(-0.0, 0.0, -0.25);
    poses[1].tip = Vec3::new(f64::NEG_INFINITY, f64::NAN, -0.0);
    poses[2].tip = Vec3::new(0.0, -0.0, 0.0);
    let pools = [1, 2, 8].map(|n| ThreadPoolBuilder::new().num_threads(n).build().unwrap());
    for n in sizes() {
        let run = |scene: &ClearanceScene<'_>| {
            (
                clearance_batch(scene, &tool, &poses[..n], 0.025),
                gouge_batch(scene, &tool, &poses[..n], 0.025),
            )
        };
        let expected = pools[0].install(|| run(&scalar));
        for pool in &pools {
            let actual = pool.install(|| run(&simd));
            same_bytes(&expected, &actual);
            for (a, b) in expected.0.iter().zip(&actual.0) {
                match (a, b) {
                    (Ok(a), Ok(b)) => assert_eq!(clearance_bits(a), clearance_bits(b)),
                    (Err(a), Err(b)) => same_errors(a, b),
                    _ => panic!("{a:?} != {b:?}"),
                }
            }
            for (a, b) in expected.1.iter().zip(&actual.1) {
                match (a, b) {
                    (Ok(a), Ok(b)) => assert_eq!(gouge_bits(a), gouge_bits(b)),
                    (Err(a), Err(b)) => same_errors(a, b),
                    _ => panic!("{a:?} != {b:?}"),
                }
            }
        }
    }

    let bvh = Bvh::new(&mesh);
    let bounds = [
        Aabb3 {
            min: Vec3::new(-0.0, 0.0, 0.0),
            max: Vec3::new(1.0, 2.0, -0.0),
        },
        Aabb3 {
            min: Vec3::ONE,
            max: Vec3::ZERO,
        },
        Aabb3 {
            min: Vec3::splat(f64::NAN),
            max: Vec3::ONE,
        },
        Aabb3 {
            min: Vec3::splat(-f64::MAX),
            max: Vec3::splat(f64::MAX),
        },
    ];
    for bounds in bounds {
        let [mut a, mut b] = [Vec::new(), Vec::new()];
        assert_eq!(
            bvh.triangles_in_aabb_with_simd(&bounds, &mut a, false),
            bvh.triangles_in_aabb_with_simd(&bounds, &mut b, true),
        );
        assert_eq!(a, b);
    }
    for (from, to, radius) in [
        (Vec3::ZERO, Vec3::new(3.0, 3.0, 0.0), 0.0),
        (Vec3::ZERO, Vec3::new(0.0, 0.0, 0.0), -0.0),
        (Vec3::splat(f64::MAX), Vec3::splat(-f64::MAX), 1.0),
        (Vec3::splat(f64::NAN), Vec3::ZERO, 1.0),
        (Vec3::ZERO, Vec3::ONE, f64::INFINITY),
    ] {
        let [mut a, mut b] = [Vec::new(), Vec::new()];
        assert_eq!(
            bvh.triangles_near_segment_cylinder_with_simd(from, to, radius, &mut a, false),
            bvh.triangles_near_segment_cylinder_with_simd(from, to, radius, &mut b, true),
        );
        assert_eq!(a, b);
    }
}

#[test]
fn exact_grazing_tie_and_start_error_match_reference() {
    let mesh = mesh(
        vec![
            Vec3::new(0.0, -5.0, 1.0),
            Vec3::new(0.0, 5.0, 1.0),
            Vec3::new(0.0, 0.0, 6.0),
        ],
        vec![[0, 1, 2]; 8],
    );
    let bvh = Bvh::with_leaf_size(&mesh, 8).unwrap();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 7.0).unwrap();
    let make = |backend| {
        Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing())
            .unwrap()
            .with_backend(backend)
    };
    let query = |t_min, t_max| LocateQuery {
        guide: Point3::ZERO,
        axis: Unit3::Z,
        direction: Unit3::X,
        t_min,
        t_max,
    };
    let queries = [
        query(-10.0, 2.0),
        query(-10.0, 1.9),
        query(2.1, 10.0),
        query(2.0, 2.0),
    ];
    let scalar = make(ContactBackend::Scalar).locate_batch(&queries);
    let hit = scalar[0].as_ref().unwrap();
    assert_eq!(hit.triangle, Some(0));
    assert_eq!(hit.t.to_bits(), 2.0_f64.to_bits());
    assert!(matches!(
        scalar[1],
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
    assert!(!scalar[2].as_ref().unwrap().touched);
    assert!(scalar[3].as_ref().unwrap().touched);
    for (a, b) in scalar
        .iter()
        .zip(make(ContactBackend::Simd).locate_batch(&queries))
    {
        same_bits(a, &b);
    }
}

#[test]
fn grid_prunes_before_transform_and_replays_custom_candidates() {
    struct KeepAll;
    impl CandidateCull for KeepAll {
        fn radial_candidates(&self, packet: RadialPacket<'_>, out: &mut Vec<RadialMatch>) {
            out.clear();
            for query in 0..packet.centers.len() {
                for candidate in 0..packet.reach_squared.len() {
                    out.push(RadialMatch {
                        query: query as u32,
                        candidate: candidate as u32,
                        distance_squared: f64::from_bits(0x7ff8_0000_0000_0042),
                    });
                }
            }
        }
    }

    let mesh = mesh(
        vec![
            Vec3::new(-4.0, -2.0, -0.0),
            Vec3::new(2.0, -2.0, 0.0),
            Vec3::new(0.0, 3.0, -0.0),
            Vec3::new(1.0, 1.0, 1.0),
        ],
        vec![[0, 1, 2], [1, 2, 3]],
    );
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 4.0).unwrap();
    let make = |backend| {
        Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing())
            .unwrap()
            .with_backend(backend)
    };
    let grid = LocateGrid {
        origin: Vec3::new(-3.0, -3.0, -0.0),
        axis: Unit3::Z,
        x_dir: Unit3::X,
        nx: 33,
        ny: 27,
        step: 0.25,
        t_min: -0.0,
        t_max: 4.0,
    };
    let scalar = make(ContactBackend::Scalar);
    let tilted = Unit3::new(Vec3::new(0.0, -0.25, 1.0)).unwrap();
    for axis in [Unit3::Z, tilted] {
        let grid = LocateGrid { axis, ..grid };
        let y = axis.get().normalize().cross(Vec3::X);
        for locator in [
            make(ContactBackend::Simd),
            make(ContactBackend::Simd).with_candidate_culler(&KeepAll),
        ] {
            let hits = locator.locate_grid(&grid).unwrap();
            for (i, actual) in hits.iter().enumerate() {
                let guide = grid.origin
                    + Vec3::X * ((i % grid.nx) as f64 * grid.step)
                    + y * ((i / grid.nx) as f64 * grid.step);
                let expected = scalar.locate(&LocateQuery::axial(
                    guide, grid.axis, grid.t_min, grid.t_max,
                ));
                same_bits(&expected, actual);
            }
        }
    }
}

#[test]
fn seeded_grids_match_scalar_points_across_blocks_and_scales() {
    let mut rng = Random(0x8b84_1392_b91a_5be1);
    let pools = [1, 2, 8].map(|n| ThreadPoolBuilder::new().num_threads(n).build().unwrap());
    let budget = ToleranceBudget::finishing();
    for scale in [1e-9_f64, 1.0, 1e6, 1e100, 0.75e140, 1.25e140, 1e145] {
        for trial in 0..5 {
            let center = rng.vector() * scale;
            let mut vertices = Vec::new();
            let mut triangles = Vec::new();
            for i in 0..36 {
                let anchor = center + rng.vector() * (scale * 3.0);
                let extent = if i % 3 == 0 {
                    scale * 0.8
                } else {
                    scale * 0.05
                };
                let index = vertices.len() as u32;
                vertices.extend((0..3).map(|_| anchor + rng.vector() * extent));
                triangles.push([index, index + 1, index + 2]);
            }
            if trial % 2 == 0 {
                let index = vertices.len() as u32;
                let far = 2e140;
                vertices.extend([
                    Vec3::splat(far),
                    Vec3::new(far, far, -far),
                    Vec3::new(far, -far, far),
                ]);
                triangles.push([index, index + 1, index + 2]);
            }
            let mesh = mesh(vertices, triangles);
            let bvh = Bvh::new(&mesh);
            let shape = if trial % 2 == 0 {
                CutterShape::Flat {
                    diameter: 2.0 * scale,
                }
            } else {
                CutterShape::Ball {
                    diameter: 2.0 * scale,
                }
            };
            let cutter = Cutter::new(shape, 3.0 * scale).unwrap();
            let point = Locator::new(&bvh, &cutter, 0.0, &budget)
                .unwrap()
                .with_backend(ContactBackend::Scalar);
            let simd = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
            let tilted = Unit3::new(Vec3::Z + rng.vector() * 0.75).unwrap();
            for axis in [Unit3::Z, tilted] {
                let x_dir = if axis == Unit3::Z {
                    Unit3::X
                } else {
                    Unit3::new(axis.get().cross(Vec3::Y)).unwrap()
                };
                let z = axis.get().normalize();
                let x = x_dir.get().normalize();
                let x = (x - z * x.dot(z)).normalize();
                let y = z.cross(x);
                for width in 1..=8 {
                    let grid = LocateGrid {
                        origin: center + rng.vector() * (0.3 * scale),
                        axis,
                        x_dir,
                        nx: width * 2 + 1,
                        ny: 3,
                        step: scale / (width as f64 + 0.375),
                        t_min: -3.5 * scale,
                        t_max: (if trial % 2 == 0 { 1.2 } else { 4.8 }) * scale,
                    };
                    assert_eq!(
                        ((cutter.profile().max_radius() / grid.step) as usize).clamp(1, 8),
                        width
                    );
                    let expected: Vec<_> = (0..grid.nx * grid.ny)
                        .map(|i| {
                            let guide = grid.origin
                                + x * ((i % grid.nx) as f64 * grid.step)
                                + y * ((i / grid.nx) as f64 * grid.step);
                            point.locate(&LocateQuery::axial(guide, axis, grid.t_min, grid.t_max))
                        })
                        .collect();
                    for (n, pool) in pools.iter().enumerate() {
                        for locator in [&point, &simd] {
                            let actual = pool.install(|| locator.locate_grid(&grid).unwrap());
                            assert_eq!(expected.len(), actual.len());
                            for (i, (a, b)) in expected.iter().zip(&actual).enumerate() {
                                assert_eq!(
                                    serde_json::to_vec(a).unwrap(),
                                    serde_json::to_vec(b).unwrap(),
                                    "scale {scale}, trial {trial}, block {width}, pool {}, index {i}, grid {grid:?}: {a:?} vs {b:?}",
                                    [1, 2, 8][n],
                                );
                                same_bits(a, b);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn batched_gouge_and_sweeps_keep_authorized_removal() {
    use chipwise_contact::{
        LinearMove, SweepOptions, SweepStatus, gouge, swept_gouge, swept_gouge_batch,
    };
    use chipwise_geom::removal::{RemovalPlane, RemovalVolume, RemovalVolumes};

    let floor = mesh(
        vec![
            Point3::new(-4.0, -4.0, 0.0),
            Point3::new(4.0, -4.0, 0.0),
            Point3::new(4.0, 4.0, 0.0),
            Point3::new(-4.0, 4.0, 0.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let tool = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 2.0).unwrap(),
        AssemblyGeometry {
            stickout: 5.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let pose = |x| ToolPose {
        tip: Point3::new(x, 0.0, -0.25),
        axis: Unit3::Z,
    };
    let poses = [pose(-1.0), pose(1.0)];
    let motions = [LinearMove::new(poses[0], poses[1], &tool).unwrap()];
    let options = SweepOptions::default();
    let volume = RemovalVolume::new(
        Aabb3 {
            min: Point3::splat(-3.0),
            max: Point3::splat(3.0),
        },
        vec![RemovalPlane {
            at: Point3::new(0.0, 0.0, 3.0),
            normal: Unit3::Z,
        }],
    )
    .unwrap();

    for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
        let mut scene = ClearanceScene::with_backend(backend);
        scene.add_part("floor", &floor, 0.0, 0.0).unwrap();
        let forbidden = gouge(&scene, &tool, poses[0], options.tolerance).unwrap();
        assert!(forbidden.gouging);
        assert!(!matches!(
            swept_gouge(&scene, &tool, &motions[0], options)
                .unwrap()
                .status,
            SweepStatus::Clear
        ));

        scene.set_authorized_removal(RemovalVolumes::new(vec![volume.clone()]));
        let batch = gouge_batch(&scene, &tool, &poses, options.tolerance);
        for (&pose, report) in poses.iter().zip(batch) {
            let expected = gouge(&scene, &tool, pose, options.tolerance).unwrap();
            assert!(!expected.gouging);
            let actual = report.unwrap();
            assert_eq!(expected, actual);
            assert_eq!(gouge_bits(&expected), gouge_bits(&actual));
        }
        let sweep = swept_gouge(&scene, &tool, &motions[0], options).unwrap();
        let batch = swept_gouge_batch(&scene, &tool, &motions, options)
            .pop()
            .unwrap()
            .unwrap();
        assert!(matches!(sweep.status, SweepStatus::Clear));
        assert_eq!(sweep, batch);
        assert_eq!(sweep.min_sampled.to_bits(), batch.min_sampled.to_bits());
        assert_eq!(sweep.lower_bound.to_bits(), batch.lower_bound.to_bits());
    }
}
