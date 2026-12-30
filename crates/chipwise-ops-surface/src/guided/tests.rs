use super::*;
use chipwise_geom::{FaceId, FaceInfo, SurfaceHint, Unit3, Vec3};

fn sheets(tilted: bool) -> (TriMesh, Rigid<Chart, Part>, GuidedRows) {
    let y = if tilted { Unit3::Z } else { Unit3::Y };
    let frame =
        Rigid::<Chart, Part>::from_axes(Point3::new(25., -5., 7.), Unit3::X, y, 1e-9).unwrap();
    let pos = |x, y, z| {
        frame
            .apply_point(PointIn::new(Point3::new(x, y, z)))
            .into_inner()
    };
    let a = pos(0., 0., 0.);
    let b = pos(12., 0., 0.);
    let c = pos(12., 3., 0.);
    let d = pos(0., 3., 0.);
    // A tiny second layer away from any pass or half-pitch witness.
    let mesh = TriMesh::new(
        vec![
            a,
            b,
            c,
            d,
            pos(2.09, 1.01, 1.),
            pos(2.12, 1.01, 1.),
            pos(2.1, 1.06, 1.),
        ],
        vec![[0, 1, 2], [0, 2, 3], [4, 5, 6]],
        vec![FaceId(0), FaceId(0), FaceId(1)],
        vec![0, 1, 2]
            .into_iter()
            .map(|i| FaceInfo {
                id: FaceId(i),
                hint: SurfaceHint::Freeform,
            })
            .collect(),
        Default::default(),
    )
    .unwrap();
    let rows = GuidedRows {
        rails: [vec![a, b], vec![d, c]],
        closed: false,
        stepover_mm: 0.5,
        direction: CuttingDirection::Zigzag,
    };
    (mesh, frame, rows)
}

#[test]
fn a_locked_side_index_is_equivalent_to_the_top_and_wholly_upward() {
    let run = |tilted| {
        let (mesh, frame, rows) = sheets(tilted);
        let selected = Selection {
            target: Target::Faces(vec![FaceId(0)]),
            ..Default::default()
        };
        let drive = GuideSurface {
            mesh: &mesh,
            selection: &selected,
            frame,
            radius_mm: 2.,
            allowance_mm: 0.1,
            scallop_height_mm: None,
            tolerance_mm: 0.01,
            mesh_deflection_mm: 0.01,
        };
        let plan = rows.prepare(drive, &CancellationToken::default()).unwrap();
        assert_eq!(plan.rows.len(), 6);
        plan.rows
    };
    for ((a, rev_a), (b, rev_b)) in run(false).into_iter().zip(run(true)) {
        assert_eq!(rev_a, rev_b);
        assert_eq!(a.points().len(), b.points().len());
        for (x, y) in a.points().iter().zip(b.points()) {
            assert!(x.distance(*y) < 1e-10, "{x:?} and {y:?}");
        }
    }
}

#[test]
fn reject_extra_layers_unknown_support_and_cancellation() {
    let (mesh, frame, rows) = sheets(false);
    let stop = CancellationToken::default();
    let attempt = |ids: Vec<u32>, guides: &GuidedRows| {
        let selection = Selection {
            target: Target::Faces(ids.into_iter().map(FaceId).collect()),
            ..Default::default()
        };
        let drive = GuideSurface {
            mesh: &mesh,
            selection: &selection,
            frame,
            radius_mm: 2.,
            allowance_mm: 0.,
            scallop_height_mm: None,
            tolerance_mm: 0.01,
            mesh_deflection_mm: 0.01,
        };
        guides.prepare(drive, &stop).err().unwrap()
    };
    assert!(attempt(vec![0, 1], &rows).contains("overlap"));
    for id in [2, 17] {
        assert!(attempt(vec![0, id], &rows).contains("mesh"));
    }
    let mut wrong = rows.clone();
    for q in &mut wrong.rails[1] {
        *q -= Vec3::Z;
    }
    assert!(attempt(vec![0], &wrong).contains("height"));
    stop.cancel();
    assert!(attempt(vec![0], &rows).contains("canceled"));
}

#[test]
fn short_terminal_segments_do_not_erase_an_inset_or_a_corner() {
    let mut row = vec![
        Point2::ZERO,
        Point2::new(0.001, 0.),
        Point2::new(2., 0.),
        Point2::new(2., 2.),
    ];
    inset_ends(&mut row, 0.02).unwrap();
    assert_eq!(row.len(), 3);
    assert!(row[0].distance(Point2::new(0.02, 0.)) < 1e-10);
    assert_eq!(row[1], Point2::new(2., 0.));
    assert!(row[2].distance(Point2::new(2., 1.98)) < 1e-10);
    assert!(inset_ends(&mut row, 2.).is_err());
}

#[test]
fn one_way_keeps_the_next_pass_on_its_requested_side_after_swapping_guides() {
    let (mesh, frame, mut rows) = sheets(true);
    let selection = Selection {
        target: Target::Faces(vec![FaceId(0)]),
        ..Default::default()
    };
    for _ in 0..2 {
        for (direction, side) in [
            (CuttingDirection::Climb, -1.),
            (CuttingDirection::Conventional, 1.),
        ] {
            rows.direction = direction;
            let drive = GuideSurface {
                mesh: &mesh,
                selection: &selection,
                frame,
                radius_mm: 2.,
                allowance_mm: 0.,
                scallop_height_mm: None,
                tolerance_mm: 0.01,
                mesh_deflection_mm: 0.01,
            };
            let plan = rows.prepare(drive, &CancellationToken::default()).unwrap();
            for pair in plan.rows.windows(2) {
                let a = pair[0].0.points();
                let b = pair[1].0.points();
                let along = a.last().unwrap() - a[0];
                assert!(along.perp_dot(b[0] - a[0]) * side > 0.);
                assert!(along.dot(b.last().unwrap() - b[0]) > 0.);
            }
        }
        rows.rails.swap(0, 1);
    }
}

#[test]
fn near_coincident_rail_knots_remain_witnesses_without_tiny_motion_blocks() {
    let (mesh, frame, mut rows) = sheets(false);
    for (i, rail) in rows.rails.iter_mut().enumerate() {
        rail.insert(1, rail[0] + Vec3::X * (5. + i as f64 * 0.00000025));
    }
    let selection = Selection {
        target: Target::Faces(vec![FaceId(0)]),
        ..Default::default()
    };
    let plan = rows
        .prepare(
            GuideSurface {
                mesh: &mesh,
                selection: &selection,
                frame,
                radius_mm: 2.,
                allowance_mm: 0.,
                scallop_height_mm: None,
                tolerance_mm: 0.01,
                mesh_deflection_mm: 0.01,
            },
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(plan.rows.iter().all(|(p, _)| p.points().len() == 2));
    for offset in [0., 0.00000025] {
        assert!(
            plan.stations
                .iter()
                .any(|(s, _)| (s.point.x - 30. - offset).abs() < 1e-9)
        );
    }
}

#[test]
fn through_hole_in_the_rim_band_does_not_disappear_with_tessellation_error() {
    // The 20 × 10 micron opening lies between longitudinal stations
    // and inside the rim tolerance of 0.04 mm.
    let x = [0., 2.11, 2.13, 12.];
    let y = [0., 0.01, 0.02, 3.];
    let points: Vec<_> = y
        .into_iter()
        .flat_map(|y| x.map(|x| Point3::new(x, y, 0.)))
        .collect();
    let mut triangles = Vec::new();
    for i in 0..3 {
        for j in 0..3 {
            if (i, j) != (1, 1) {
                let k = 4 * i + j;
                triangles.extend([[k, k + 1, k + 5], [k, k + 5, k + 4]]);
            }
        }
    }
    let id = FaceId(0);
    let rows = GuidedRows {
        rails: [vec![points[0], points[3]], vec![points[12], points[15]]],
        closed: false,
        stepover_mm: 0.5,
        direction: CuttingDirection::Zigzag,
    };
    let faces = vec![id; triangles.len()];
    let mesh = TriMesh::new(
        points,
        triangles,
        faces,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap();
    let selection = Selection {
        target: Target::Faces(vec![id]),
        ..Default::default()
    };
    let drive = GuideSurface {
        mesh: &mesh,
        selection: &selection,
        frame: Rigid::<Chart, Part>::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap(),
        radius_mm: 3.,
        allowance_mm: 0.,
        scallop_height_mm: None,
        tolerance_mm: 0.01,
        mesh_deflection_mm: 0.03,
    };
    let reason = rows
        .prepare(drive, &CancellationToken::default())
        .err()
        .unwrap();
    assert!(reason.contains("opening"), "{reason}");
}

#[test]
fn a_close_neighbor_cannot_stand_in_for_a_missing_row_or_overcut_it() {
    use chipwise_geom::Curve3;
    use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId};

    let (mesh, frame, mut rails) = sheets(false);
    rails.stepover_mm = 0.15;
    let stop = CancellationToken::default();
    let plan = rails
        .prepare(
            GuideSurface {
                mesh: &mesh,
                selection: &Selection {
                    target: Target::Faces(vec![FaceId(0)]),
                    ..Default::default()
                },
                frame,
                radius_mm: 2.,
                allowance_mm: 0.1,
                scallop_height_mm: None,
                tolerance_mm: 0.01,
                mesh_deflection_mm: 0.,
            },
            &stop,
        )
        .unwrap();
    let segment = |i: usize, z, pass| {
        let xy = plan.rows[i].0.points();
        let tip = |q: Point2| frame.apply_point(PointIn::new(q.extend(z))).into_inner();
        Move {
            curve: Curve3::Line {
                from: tip(xy[0]),
                to: tip(*xy.last().unwrap()),
            },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(700.),
            tag: MoveTag {
                pass,
                ..MoveTag::default()
            },
        }
    };
    let moves: Vec<_> = (0..plan.rows.len())
        .map(|i| segment(i, 0.1, Some(i as u32)))
        .collect();
    let run = |moves| {
        let path = Toolpath {
            op: OpId("strip".into()),
            tool: ToolId("ball".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        };
        plan.survey(&Bvh::new(&mesh), &path, &stop)
    };
    assert_eq!(run(moves.clone()).unwrap().rows, 20);
    let mut missing = moves.clone();
    missing[5].tag.pass = None;
    assert!(run(missing).unwrap_err().contains("no matching cut"));
    // At half pitch the ball rises 1.41 µm, so a 10.8 µm overcut is
    // within tolerance at both adjacent samples. The correct pass still
    // reaches the requested height. Only an all-pass lower check sees it.
    let mut extra = moves;
    extra.push(segment(5, 0.1 - 0.0108, Some(100)));
    assert!(
        run(extra)
            .unwrap_err()
            .contains("below the normal allowance")
    );
}
