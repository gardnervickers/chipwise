use super::*;
use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint, glam::DQuat};

fn strip(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>, labels: Vec<FaceId>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles,
        labels,
        (0..3)
            .map(|i| FaceInfo {
                id: FaceId(i),
                hint: SurfaceHint::Freeform,
            })
            .collect(),
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn directed_ribbon_preserves_every_crossing_and_rejects_a_fold() {
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_rotation_x(0.9) * DQuat::from_rotation_y(-0.43),
    ] {
        for reverse in [false, true] {
            for gap in [0., 1e-6] {
                let pose = |x, y, z| rotation * Point3::new(x, y, z) + Point3::new(4., -2., 8.);
                let mesh = strip(
                    [-1., 0., gap, 1.]
                        .into_iter()
                        .flat_map(|x| [-1., 1.].map(move |y| pose(x, y, 0.001 * x * x)))
                        .collect(),
                    if gap == 0. {
                        vec![[0, 2, 3], [0, 3, 1], [2, 6, 7], [2, 7, 3]]
                    } else {
                        vec![[0, 2, 3], [0, 3, 1], [4, 6, 7], [4, 7, 5]]
                    },
                    vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)],
                );
                let mut ends = [-0.8, 0.8].map(|x| Contact {
                    point: pose(x, 0., 0.0008),
                    normal: Unit3::new(rotation * Point3::Z).unwrap(),
                });
                if reverse {
                    ends.reverse()
                }
                let mut order = Vec::new();
                let result = Track::default().trace(
                    &ContactDomain::MESH,
                    &Bvh::new(&mesh),
                    ends,
                    0.002,
                    |face, normal, r, _, _| {
                        assert!(normal.get().dot(rotation * Point3::Z) > 0.99);
                        assert_eq!((r[1] - r[0]).dot(rotation * Point3::X) < 0., reverse);
                        order.push(face.0);
                        Ok(())
                    },
                );
                if gap == 0. {
                    result.unwrap();
                    order.dedup();
                    assert_eq!(order, if reverse { [1, 0] } else { [0, 1] });
                } else {
                    assert!(result.is_err())
                }
            }
        }
    }
}

#[test]
fn identical_positions_are_not_mates_or_proof_of_trim_membership() {
    let mesh = strip(
        [-1., 0., 1.]
            .into_iter()
            .flat_map(|x| [-1., 1.].map(move |y| Point3::new(x, y, 0.)))
            .collect(),
        vec![[0, 2, 3], [0, 3, 1], [2, 4, 5], [2, 5, 3]],
        vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)],
    );
    let probe = |domain: &ContactDomain| {
        let ends = [-0.9, 0.7].map(|x| Contact {
            point: Point3::new(x, 0., 0.),
            normal: Unit3::Z,
        });
        Track::default().trace(domain, &Bvh::new(&mesh), ends, 0.01, |_, _, _, _, _| Ok(()))
    };
    let chord = |vertices, face, edge, mate| TrimChord {
        vertices,
        face: FaceId(face),
        edge,
        mate: Some(FaceId(mate)),
        normal: Unit3::Z,
        deviation: 0.,
        planar_circle: None,
    };
    for (id, expected) in [(6, Ok(())), (8, Err(TrackBreak::Source))] {
        let domain = ContactDomain::placed(
            4,
            vec![chord([2, 3], 0, 6, 1), chord([3, 2], 1, id, 0)],
            BTreeSet::new(),
        );
        assert_eq!(probe(&domain), expected);
    }
}

#[test]
fn a_chord_outside_the_polygon_is_still_inside_the_placed_hole() {
    // A hole of radius one with angular samples +/-0.2 rad. The track at
    // x=0.995 lies wholly in the mesh, but dips inside the physical trim.
    for angle in [0.2_f64, 0.05] {
        let (y, x) = chipwise_trig::sin_cos(angle);
        let mesh = strip(
            [x, 2.]
                .into_iter()
                .flat_map(|x| [-y, y].map(move |y| Point3::new(x, y, 0.)))
                .collect(),
            vec![[0, 2, 3], [0, 3, 1]],
            vec![FaceId(0); 2],
        );
        let domain = ContactDomain::placed(
            2,
            vec![TrimChord {
                vertices: [1, 0],
                face: FaceId(0),
                edge: 1,
                mate: None,
                normal: Unit3::Z,
                deviation: 1. - x,
                planar_circle: Some((Point3::ZERO, 1.)),
            }],
            BTreeSet::new(),
        );
        let probe = |domain: &ContactDomain, x| {
            let ends = [-0.01, 0.01].map(|y| Contact {
                point: Point3::new(x, y, 0.),
                normal: Unit3::Z,
            });
            Track::default().trace(domain, &Bvh::new(&mesh), ends, 0.01, |_, _, _, _, _| Ok(()))
        };
        assert_eq!(probe(&domain, 1.002), Ok(()));
        assert!(probe(&domain, 0.995).is_err());
        assert_eq!(probe(&ContactDomain::MESH, 0.995).is_ok(), x < 0.995);
    }
}

#[test]
fn an_inverted_facet_does_not_cover_a_missing_interval() {
    let mesh = strip(
        [-1., 0., 1.]
            .into_iter()
            .flat_map(|x| [-1., 1.].map(move |y| Point3::new(x, y, 0.)))
            .collect(),
        vec![[0, 2, 3], [0, 3, 1], [2, 5, 4], [2, 3, 5]],
        vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)],
    );
    let ends = [-0.9, 0.7].map(|x| Contact {
        point: Point3::new(x, 0., 0.),
        normal: Unit3::Z,
    });
    assert_eq!(
        Track::default().trace(
            &ContactDomain::MESH,
            &Bvh::new(&mesh),
            ends,
            0.01,
            |_, _, _, _, _| Ok(())
        ),
        Err(TrackBreak::Gap)
    );
}

#[test]
fn vertex_crossing_needs_an_eligible_oriented_fan() {
    // Same point of contact, once inside a patch and once the only
    // connection between two disjoint strips. Change only the incidence.
    for connected in [true, false] {
        let mut triangles = vec![[0, 1, 2], [0, 3, 4]];
        if connected {
            triangles.extend([[0, 2, 3], [0, 4, 1]])
        }
        let labels = vec![FaceId(0); triangles.len()];
        let mesh = strip(
            vec![Point3::ZERO, Point3::X, Point3::Y, -Point3::X, -Point3::Y],
            triangles,
            labels,
        );
        for reverse in [false, true] {
            let mut ends = [-0.29, 0.61].map(|x| Contact {
                point: Point3::new(x, 0.3 * x, 0.),
                normal: Unit3::Z,
            });
            if reverse {
                ends.reverse()
            }
            let result = Track::default().trace(
                &ContactDomain::MESH,
                &Bvh::new(&mesh),
                ends,
                0.01,
                |_, _, _, _, _| Ok(()),
            );
            assert_eq!(result.is_ok(), connected, "{result:?}");
        }
    }
}

#[test]
fn tracks_cannot_switch_between_parallel_branches_within_contact_tolerance() {
    let mesh = strip(
        [0., 1e-6]
            .into_iter()
            .flat_map(|z| [(-1., -1.), (1., -1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, z)))
            .collect(),
        vec![[0, 1, 2], [3, 4, 5]],
        vec![FaceId(0), FaceId(1)],
    );
    for reverse in [true, false] {
        let mut ends = [(-0.2, 0.), (0.2, 1e-6)].map(|(x, z)| Contact {
            point: Point3::new(x, 0., z),
            normal: Unit3::Z,
        });
        if reverse {
            ends.reverse()
        }
        assert_eq!(
            Track::default().trace(
                &ContactDomain::MESH,
                &Bvh::new(&mesh),
                ends,
                0.01,
                |_, _, _, _, _| Ok(())
            ),
            Err(TrackBreak::Fold)
        );
    }
}

#[test]
fn only_a_rolling_contact_on_the_placed_rim_can_follow_the_arc() {
    let angle = 0.1_f64;
    let (y, x) = chipwise_trig::sin_cos(angle);
    let mesh = strip(
        [x, 2.]
            .into_iter()
            .flat_map(|x| [-y, y].map(move |y| Point3::new(x, y, 0.)))
            .collect(),
        vec![[0, 2, 3], [0, 3, 1]],
        vec![FaceId(0); 2],
    );
    let domain = ContactDomain::placed(
        2,
        vec![TrimChord {
            vertices: [1, 0],
            face: FaceId(0),
            edge: 1,
            mate: Some(FaceId(1)),
            normal: Unit3::Z,
            deviation: 1. - x,
            planar_circle: Some((Point3::ZERO, 1.)),
        }],
        BTreeSet::new(),
    );
    for reverse in [true, false] {
        for (delta, rolling, protect) in [
            (0., true, false),
            (1e-6, true, false),
            (0., false, false),
            (0., true, true),
        ] {
            let mut ends = [-0.01, 0.02].map(|y| Contact {
                point: Point3::new(x + delta, y, 0.),
                normal: if rolling {
                    Unit3::new(Point3::new(-1., 0., 1.)).unwrap()
                } else {
                    Unit3::Z
                },
            });
            if reverse {
                ends.reverse()
            }
            let result =
                Track::default().trace(&domain, &Bvh::new(&mesh), ends, 0.01, |id, _, _, _, _| {
                    if protect && id == FaceId(1) {
                        Err(TrackBreak::Protected)
                    } else {
                        Ok(())
                    }
                });
            assert_eq!(
                result.is_ok(),
                delta == 0. && rolling && !protect,
                "{result:?}"
            );
        }
    }
}

#[test]
fn crossover_follows_a_fold_and_never_crosses_a_crack_or_an_avoid_face() {
    // Two 0.45 mm banks at about 11 and 79 degrees. Their chord is
    // shorter than 0.82 mm, their connected route is 0.90 mm.
    let leg = 0.45_f64 / 26_f64.sqrt();
    let first = Point3::new(5. * leg, 0., leg);
    let second = Point3::new(leg, 0., 5. * leg);
    assert!((first + second).length() < 0.82);
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_rotation_x(-0.9) * DQuat::from_rotation_y(0.7),
    ] {
        let position = |x: Point3| rotation * x + Point3::new(1., 5., -4.);
        let axis = Unit3::new(rotation * Point3::Z).unwrap();
        for crack in [false, true] {
            let start = first
                + if crack {
                    Point3::X * 1e-6
                } else {
                    Point3::ZERO
                };
            let seam = if crack { 6 } else { 4 };
            let mesh = strip(
                [-Point3::X, Point3::ZERO, first, start, start + second]
                    .into_iter()
                    .flat_map(|p| [-0.1, 0.1].map(move |y| position(p + Point3::Y * y)))
                    .collect(),
                vec![
                    [0, 2, 3],
                    [0, 3, 1],
                    [2, 4, 5],
                    [2, 5, 3],
                    [seam, 8, 9],
                    [seam, 9, seam + 1],
                ],
                vec![
                    FaceId(0),
                    FaceId(0),
                    FaceId(1),
                    FaceId(1),
                    FaceId(2),
                    FaceId(2),
                ],
            );
            let mut selection = Selection {
                slope: Some((0., 5f64.to_radians())),
                ..Default::default()
            };
            let build = |scope: &Selection, width| {
                Crossover::build(&ContactDomain::MESH, &mesh, scope, axis, width, || false).unwrap()
            };
            let point = |fraction: f64| [position(start + second * fraction); 2];
            let band = build(&selection, 0.82);
            assert!(band.covers(2, [position(first * 0.95); 2]));
            assert_eq!(band.covers(5, point(0.25)), !crack);
            assert!(!band.covers(4, point(0.99)));
            assert_eq!(build(&selection, 1.1).covers(4, point(0.99)), !crack);
            selection.avoid.push(Avoid {
                name: "Avoid wall".into(),
                geometry: AvoidGeometry::Faces(vec![FaceId(2)]),
                clearance: 0.,
            });
            assert!(!build(&selection, 1.1).covers(5, point(0.25)));
            selection.avoid[0].geometry = AvoidGeometry::Faces(vec![FaceId(1)]);
            assert!(
                Crossover::build(&ContactDomain::MESH, &mesh, &selection, axis, 1.1, || false)
                    .is_err()
            );
        }
    }
}
