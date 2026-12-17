use chipwise_contact::{
    ContactBackend, ContactError, ContactFeature, LocateContact, LocateGrid, LocateQuery, Locator,
    ToolPose,
};
use chipwise_cutter::{Cutter, CutterShape, SegmentRole};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, PointIn, SurfaceHint, TriMesh, Unit3, Vec3, VecIn,
    glam::DQuat, tolerance::ToleranceBudget,
};

fn mesh(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn bottom_disk_follows_the_prepared_profile_and_allowance() {
    let part = mesh(vec![Vec3::ZERO, Vec3::X, Vec3::Y], vec![[0, 1, 2]]);
    let bvh = Bvh::new(&part);
    for (shape, radius) in [
        (CutterShape::Flat { diameter: 6.0 }, Some(3.0)),
        (
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            Some(2.0),
        ),
        (CutterShape::Ball { diameter: 6.0 }, None),
    ] {
        let cutter = Cutter::new(shape, 10.0).unwrap();
        for allowance in [0.0, 0.25] {
            let locator =
                Locator::new(&bvh, &cutter, allowance, &ToleranceBudget::finishing()).unwrap();
            assert_eq!(
                locator.cutting_bottom_disk(),
                radius.map(|r| (-allowance, r))
            );
        }
    }
}

#[test]
fn pose_maps_tip_and_axis_and_stabilizes_near_both_poles() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<ContactError>();
    send_sync::<Locator<'_>>();
    for axis in [
        Unit3::Z,
        Unit3::NEG_Z,
        Unit3::X,
        Unit3::new(Vec3::new(1e-18, -1e-19, -1.0)).unwrap(),
        Unit3::new(Vec3::new(1e-18, -1e-19, 1.0)).unwrap(),
        Unit3::new(Vec3::new(1.0, 2.0, -3.0)).unwrap(),
    ] {
        let tip = Vec3::new(42.0, -13.0, 17.0);
        let pose = ToolPose { tip, axis };
        let frame = pose.to_tool_frame().unwrap();
        assert_eq!(
            frame.apply_point(PointIn::new(tip)).into_inner(),
            Vec3::ZERO
        );
        assert!((frame.apply_vec(VecIn::new(axis.get())).into_inner() - Vec3::Z).length() < 2e-15);
    }
    assert!(matches!(
        ToolPose {
            tip: Vec3::NAN,
            axis: Unit3::X
        }
        .to_tool_frame(),
        Err(ContactError::NonFinite { .. })
    ));
}

#[test]
fn rejected_inputs_and_empty_mesh() {
    let empty = mesh(vec![], vec![]);
    let bvh = Bvh::new(&empty);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap();
    let budget = ToleranceBudget::finishing();
    assert!(matches!(
        Locator::new(&bvh, &cutter, -1.0, &budget),
        Err(ContactError::InvalidAllowance(_))
    ));
    for allowance in [f64::NAN, f64::INFINITY] {
        assert!(matches!(
            Locator::new(&bvh, &cutter, allowance, &budget),
            Err(ContactError::NonFinite { .. })
        ));
    }
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let guide = Vec3::new(0.0, 0.0, 1.0);
    let mut query = LocateQuery::axial(guide, Unit3::Z, -4.0, 3.0);
    let miss = locator.locate(&query).unwrap();
    assert!(!miss.touched);
    assert_eq!(
        (miss.t, miss.tip, miss.cc_point),
        (-4.0, -3.0 * Vec3::Z, -3.0 * Vec3::Z)
    );
    query.t_max = -5.0;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::InvalidInterval { .. })
    ));
    query.t_max = f64::INFINITY;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::NonFinite { .. })
    ));
    query.t_max = 3.0;
    query.direction = Unit3::X;
    let miss = locator.locate(&query).unwrap();
    assert!(!miss.touched);
    assert_eq!(miss.tip, guide - 4.0 * Vec3::X);
    query.guide = Vec3::NAN;
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::NonFinite { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::ZERO, Vec3::Z, 0.0, 1.0),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::Z, Vec3::ZERO, 0.0, 1.0),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        LocateQuery::new(guide, Vec3::Z, Vec3::splat(f64::INFINITY), 0.0, 1.0),
        Err(ContactError::NonFinite { .. })
    ));

    let mut grid = LocateGrid {
        origin: guide,
        axis: Unit3::Z,
        x_dir: Unit3::X,
        nx: usize::MAX,
        ny: 2,
        step: 1.0,
        t_min: 0.0,
        t_max: 10.0,
    };
    assert!(matches!(
        locator.locate_grid(&grid),
        Err(ContactError::InvalidGrid { .. })
    ));
    grid.nx = 0;
    assert!(locator.locate_grid(&grid).unwrap().is_empty());
    grid.x_dir = Unit3::Z;
    assert!(matches!(
        locator.locate_grid(&grid),
        Err(ContactError::InvalidGrid { .. })
    ));
}

#[test]
fn finite_interval_distinguishes_above_tool_collision_grazing_and_contact() {
    let floor = || {
        vec![
            Vec3::new(-2.0, -2.0, 0.0),
            Vec3::new(2.0, -2.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        ]
    };
    let mut points = floor();
    points.extend(floor().into_iter().map(|p| p + 7.0 * Vec3::Z));
    let mesh = mesh(points, vec![[0, 1, 2], [3, 4, 5]]);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 2.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let at = |lo, hi| locator.locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, lo, hi));
    let first = at(-2.0, 6.0);
    assert!(matches!(
        first,
        Err(ContactError::StartInCollision { triangle: 1, .. })
    ));
    let cap = at(-2.0, 5.0).unwrap();
    assert_eq!(
        (cap.t, cap.band_index, cap.role),
        (5.0, None, SegmentRole::NonCutting)
    );
    assert_eq!(at(-2.0, 4.0).unwrap().t, 0.0); // Upper triangle clears above the tool.
    assert_eq!(at(0.0, 0.0).unwrap().t, 0.0);
    assert!(at(0.0, 0.0).unwrap().touched);
    assert!(matches!(
        at(-4.0, -1.0),
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
    assert!(!at(-4.0, -3.0).unwrap().touched);
    let away = locator
        .locate(&LocateQuery::axial(Vec3::X * 100.0, Unit3::Z, -4.0, 4.0))
        .unwrap();
    assert!(!away.touched);
}

#[test]
fn tangent_vertical_facet_band_boundary_and_degenerate_triangles() {
    let mesh = mesh(
        vec![
            Vec3::new(1.0, -2.0, 0.0),
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(1.0, 0.0, 3.0),
            Vec3::new(-1.0, 0.0, 5.0),
        ],
        vec![[0, 1, 2], [3, 3, 3]],
    );
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 3.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let at = |lo, hi| {
        locator
            .locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, lo, hi))
            .unwrap()
    };
    let vertex = at(-2.0, 10.0);
    assert_eq!(
        (vertex.t, vertex.triangle, vertex.feature),
        (4.0, Some(1), ContactFeature::Vertex(3))
    );
    assert!(vertex.cc_normal.is_none());
    let side = at(-2.0, 1.0);
    assert_eq!((side.t, side.triangle), (1.0, Some(0)));
    assert!((side.cc_point.x - 1.0).abs() < 1e-12 && side.cc_point.y.abs() < 1e-12);
}

#[test]
fn a_radial_shoulder_has_a_solid_core_at_the_band_join() {
    let mesh = mesh(
        vec![
            Vec3::new(0.2, -0.1, 2.0),
            Vec3::new(0.2, 0.1, 2.0),
            Vec3::new(0.3, 0.0, 2.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::TSlot {
            diameter: 4.0,
            width: 2.0,
            neck_diameter: 2.0,
        },
        4.0,
    )
    .unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let query = LocateQuery::axial(Vec3::ZERO, Unit3::Z, -4.0, 0.0);
    assert!(matches!(
        locator.locate(&query),
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
}

#[test]
fn horizontal_facet_witness_rotates_about_the_tool_axis() {
    let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
    let triangle = [
        Vec3::new(-4.0, -4.0, 0.0),
        Vec3::new(4.0, -4.0, 0.0),
        Vec3::new(0.0, 5.0, 0.0),
    ];
    let contact = |rotation: DQuat| {
        let mesh = mesh(triangle.map(|p| rotation * p).to_vec(), vec![[0, 1, 2]]);
        let bvh = Bvh::new(&mesh);
        let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
        locator
            .locate(&LocateQuery::axial(Vec3::ZERO, Unit3::Z, -1.0, 4.0))
            .unwrap()
    };
    let reference = contact(DQuat::IDENTITY);
    let rotation = DQuat::from_rotation_z(1.9);
    let rotated = contact(rotation);
    assert_eq!(
        (reference.feature, rotated.feature),
        (ContactFeature::Facet, ContactFeature::Facet)
    );
    assert!((rotation * reference.cc_point - rotated.cc_point).length() < 1e-12);
}

const WALL_SLOPE: f64 = 0.6;
const TIE_RADIUS: f64 = 1.0;
/// Ball, bull and flat end mills of one radius, by corner radius. The
/// bull's corner meets a sloped edge where its solve iterates.
const TIE_CORNERS: [f64; 3] = [TIE_RADIUS, 0.25, 0.0];

fn tie_cutter(corner: f64) -> CutterShape {
    let diameter = 2.0 * TIE_RADIUS;
    if corner == TIE_RADIUS {
        CutterShape::Ball { diameter }
    } else if corner == 0.0 {
        CutterShape::Flat { diameter }
    } else {
        CutterShape::Bull {
            diameter,
            corner_radius: corner,
        }
    }
}

/// Tip height of a [tie_cutter] centred on a line or plane through the
/// origin that rises at `slope` across the tool axis: its corner circle,
/// `corner` wide, touches where the profile's slope matches.
fn support(corner: f64, slope: f64) -> f64 {
    slope * (TIE_RADIUS - corner) + corner * (slope.hypot(1.0) - 1.0)
}

/// Two walls meeting along the Y axis, falling at [WALL_SLOPE] from the
/// crease into a ridge (`sign` -1) or rising into a groove (`sign` 1).
/// The crease rises at `crease_slope` along Y. Triangle 0 holds the crease
/// as 0-1 and triangle 1 as 1-0, or the reverse when `flip` is set. `lift`
/// raises triangle 1 alone, on its own copy of the crease.
fn walls(sign: f64, crease_slope: f64, flip: bool, lift: f64) -> TriMesh {
    let crease = |y: f64| Vec3::new(0.0, y, crease_slope * y);
    let wall = |x: f64| Vec3::new(x, 0.0, sign * WALL_SLOPE * x.abs());
    let lifted = |p: Vec3| p + lift * Vec3::Z;
    let mut vertices = vec![crease(-4.0), crease(4.0), wall(-3.0), lifted(wall(3.0))];
    let (a, b) = if lift == 0.0 {
        (0, 1)
    } else {
        vertices.extend([lifted(crease(-4.0)), lifted(crease(4.0))]);
        (4, 5)
    };
    let triangles = if flip {
        vec![[1, 0, 2], [a, b, 3]]
    } else {
        vec![[0, 1, 2], [b, a, 3]]
    };
    mesh(vertices, triangles)
}

/// Frames a part is re-expressed in: the cyclic axis permutations of the
/// rotated twins, and turns about each kind of axis.
fn tie_turns() -> [DQuat; 6] {
    let cyclic = DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5);
    [
        DQuat::IDENTITY,
        cyclic,
        cyclic.conjugate(),
        DQuat::from_rotation_x(18.0_f64.to_radians()),
        DQuat::from_rotation_z(1.9),
        DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
    ]
}

/// The contact at each guide `dx` beside the crease, with `y` from -2 to 2,
/// with the part, guides and axis turned into each of [tie_turns], found
/// through every traversal: two BVH leaf sizes, both backends, and single,
/// batched and gridded locates. Each comes with its label and guide `y`.
fn crease_contacts(part: &TriMesh, corner: f64, dx: f64) -> Vec<(String, f64, LocateContact)> {
    const STEP: f64 = 0.125;
    let shape = tie_cutter(corner);
    let cutter = Cutter::new(shape.clone(), 4.0).unwrap();
    let budget = ToleranceBudget::finishing();
    let ys: Vec<f64> = (0..=32).map(|i| -2.0 + STEP * f64::from(i)).collect();
    let mut contacts = Vec::new();
    for (turn_index, turn) in tie_turns().into_iter().enumerate() {
        let turned = mesh(
            part.vertices().iter().map(|&p| turn * p).collect(),
            part.triangles().to_vec(),
        );
        let axis = Unit3::new(turn * Vec3::Z).unwrap();
        let queries: Vec<_> = ys
            .iter()
            .map(|&y| LocateQuery::axial(turn * Vec3::new(dx, y, 0.0), axis, -2.0, 5.0))
            .collect();
        let grid = LocateGrid {
            origin: queries[0].guide,
            axis,
            x_dir: Unit3::new(turn * Vec3::Y).unwrap(),
            nx: ys.len(),
            ny: 1,
            step: STEP,
            t_min: -2.0,
            t_max: 5.0,
        };
        for leaf in [1, 8] {
            let bvh = Bvh::with_leaf_size(&turned, leaf).unwrap();
            for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
                let locator = Locator::new(&bvh, &cutter, 0.0, &budget)
                    .unwrap()
                    .with_backend(backend);
                let paths = [
                    (
                        "single",
                        queries.iter().map(|q| locator.locate(q)).collect(),
                    ),
                    ("batch", locator.locate_batch(&queries)),
                    ("grid", locator.locate_grid(&grid).unwrap()),
                ];
                for (path, results) in paths {
                    for (&y, result) in ys.iter().zip(results) {
                        let label = format!(
                            "{shape:?} turn {turn_index} leaf {leaf} {backend:?} {path} y {y}"
                        );
                        contacts.push((label, y, result.unwrap()));
                    }
                }
            }
        }
    }
    contacts
}

fn expect_tie_contact(
    label: &str,
    contact: &LocateContact,
    t: f64,
    triangle: u32,
    feature: ContactFeature,
) {
    assert!(contact.touched, "{label}: {contact:?}");
    assert_eq!(
        (contact.triangle, contact.feature),
        (Some(triangle), feature),
        "{label}: {contact:?}"
    );
    // Within the bull corner's refinement bound.
    assert!(
        (contact.t - t).abs() <= 1e-9,
        "{label}: expected t {t}, {contact:?}"
    );
}

/// A tool resting on a convex crease touches the one edge both walls
/// share, so either triangle reports the same contact. The first triangle
/// is the source in every frame and through every traversal, whichever way
/// round each triangle holds the edge, on a level and a sloped crease.
#[test]
fn contact_tie_on_a_shared_edge_keeps_the_first_triangle_in_every_frame() {
    for crease_slope in [0.0, 0.25] {
        for flip in [false, true] {
            let part = walls(-1.0, crease_slope, flip, 0.0);
            for corner in TIE_CORNERS {
                // Beside the crease the ball's and the flat's are closed forms.
                let offsets: &[f64] = if corner == 0.0 || corner == TIE_RADIUS {
                    &[0.0, 0.3]
                } else {
                    &[0.0]
                };
                for &dx in offsets {
                    let half_chord = (TIE_RADIUS * TIE_RADIUS - dx * dx).sqrt();
                    let rise = if dx == 0.0 {
                        support(corner, crease_slope)
                    } else if corner == 0.0 {
                        crease_slope * half_chord
                    } else {
                        half_chord * crease_slope.hypot(1.0) - TIE_RADIUS
                    };
                    for (label, y, contact) in crease_contacts(&part, corner, dx) {
                        let label = format!("slope {crease_slope} flip {flip} dx {dx} {label}");
                        let t = crease_slope * y + rise;
                        expect_tie_contact(&label, &contact, t, 0, ContactFeature::Edge([0, 1]));
                    }
                }
            }
        }
    }
}

/// A tool centred over a symmetric groove touches both walls at distinct
/// points at one height. Neither surface is closer, so the first triangle
/// is the source in every frame and through every traversal.
#[test]
fn contact_tie_between_distinct_facets_keeps_the_first_triangle_in_every_frame() {
    for flip in [false, true] {
        let part = walls(1.0, 0.0, flip, 0.0);
        for corner in TIE_CORNERS {
            let t = support(corner, WALL_SLOPE);
            for (label, _, contact) in crease_contacts(&part, corner, 0.0) {
                let label = format!("flip {flip} {label}");
                expect_tie_contact(&label, &contact, t, 0, ContactFeature::Facet);
            }
        }
    }
}

/// A wall lifted by far less than any machining tolerance but far more
/// than roundoff is truly closer: it is the source, and its height the
/// contact, in every frame, though it is the later triangle.
#[test]
fn contact_tie_yields_to_a_truly_closer_surface() {
    for lift in [1e-9, 1e-11, -1e-11] {
        let part = walls(1.0, 0.0, false, lift);
        for corner in TIE_CORNERS {
            let level = support(corner, WALL_SLOPE);
            let (t, triangle) = if lift > 0.0 {
                (level + lift, 1)
            } else {
                (level, 0)
            };
            for (label, _, contact) in crease_contacts(&part, corner, 0.0) {
                let label = format!("lift {lift} {label}");
                expect_tie_contact(&label, &contact, t, triangle, ContactFeature::Facet);
                assert!(
                    (contact.t - t).abs() <= 1e-13,
                    "{label}: expected t {t}, {contact:?}"
                );
            }
        }
    }
}

#[test]
fn contact_tie_uses_the_final_peak_even_across_overlapping_pairs() {
    // Each pair of adjacent heights is within 16 ulps of the query scale.
    // The lowest lies outside the final tie. The middle is the first
    // eligible witness and must survive until the last hit arrives.
    let guide = Vec3::X * 1024.0;
    let step = 12.0 * f64::EPSILON * guide.x;
    let vertices = [0., step, 2. * step]
        .into_iter()
        .flat_map(|z| [(-3., -3.), (3., -3.), (0., 3.)].map(|(x, y)| guide + Vec3::new(x, y, z)))
        .collect();
    let part = mesh(vertices, vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]]);
    let bvh = Bvh::new(&part);
    for shape in TIE_CORNERS.map(tie_cutter) {
        let cutter = Cutter::new(shape.clone(), 4.0).unwrap();
        let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
        for reach in [5., 1e6] {
            let query = LocateQuery::axial(guide, Unit3::Z, -reach, reach);
            let hit = locator.locate(&query).unwrap();
            assert_eq!(hit.triangle, Some(1), "{shape:?} {hit:?}");
            assert!((hit.t - 2.0 * step).abs() < 1e-14);
        }
    }
}
