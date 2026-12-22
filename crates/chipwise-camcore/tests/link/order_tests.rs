//! Ordering tests are compiled with the linker so they can inspect its schedule.

use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Rigid, SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_toolpath::{Feed, MoveTag, OpId, PoseSample, ToolId};
use proptest::prelude::*;
use rayon::ThreadPoolBuilder;

use crate::{
    axis::{Admissible, AxisDecision, AxisPriority, ChartNormal, ObstacleKind},
    chart::{ChartGeometry, CylinderChart, PlaneChart},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, SplitReason},
};

use super::*;

struct EmptyPattern;

impl Pattern for EmptyPattern {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(Vec::new())
    }
}

fn with_env<R>(chart: &dyn Chart, run: impl FnOnce(&OpInput<'_>, &PlanEnv<'_>) -> R) -> R {
    let mesh = TriMesh::new(
        vec![Point3::ZERO, Point3::X, Point3::Y],
        vec![[0, 1, 2]],
        vec![FaceId(0)],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&mesh);
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 3.0).unwrap(),
        AssemblyGeometry {
            stickout: 8.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let scene = ClearanceScene::new();
    let env = PlanEnv {
        part: &mesh,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::roughing(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    let job = OpInput {
        op: OpId("ordering coupon".into()),
        tool: ToolId("flat endmill".into()),
        chart,
        region: None,
        pattern: &EmptyPattern,
        policy: &ChartNormal,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 100.0,
            lead: 100.0,
            plunge: 100.0,
            ramp: 100.0,
            link: 100.0,
            retract: 100.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    run(&job, &env)
}

fn plane() -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap())
}

fn piece(id: u32, depth: f64, points: [(Point3, Unit3); 2]) -> ResolvedPass {
    ResolvedPass {
        info: PassInfo::cut(id, depth),
        samples: points
            .into_iter()
            .enumerate()
            .map(|(i, (tip, axis))| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                contact: None,
                tag: MoveTag {
                    pass: Some(id),
                    source: vec![i as u32],
                    ..MoveTag::default()
                },
            })
            .collect(),
        guide_parameters: Some(vec![0.0, 1.0]),
        curves: Vec::new(),
        axis_decisions: Vec::new(),
        off_contact: Vec::new(),
        split_before: None,
        split_after: None,
    }
}

fn row(id: u32, x: f64, y: f64, depth: f64) -> ResolvedPass {
    piece(
        id,
        depth,
        [
            (Point3::new(x, y, depth), Unit3::Z),
            (Point3::new(x + 1.5, y, depth), Unit3::Z),
        ],
    )
}

fn run_order(
    passes: &[ResolvedPass],
    chart: &dyn Chart,
    ordering: OrderingMode,
    allow_reverse: bool,
) -> Vec<PieceOrder> {
    with_env(chart, |job, env| {
        order(
            passes,
            job,
            env,
            &LinkOptions {
                schedule: crate::link::ScheduleOptions {
                    ordering,
                    allow_reverse,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap()
    })
}

fn pass_ids(passes: &[ResolvedPass], steps: &[PieceOrder]) -> Vec<u32> {
    steps
        .iter()
        .map(|step| passes[step.index].info.id)
        .collect()
}

fn ring(id: u32, clockwise: bool) -> ResolvedPass {
    let at = |axis: Vec3| (2.0 * axis, Unit3::new(axis).unwrap());
    let mut pass = piece(id, 0.0, [at(Vec3::X); 2]);
    let second = if clockwise { Vec3::NEG_Y } else { Vec3::Y };
    pass.samples = [Vec3::X, second, Vec3::NEG_X, -second, Vec3::X]
        .map(|direction| {
            let (tip, axis) = at(direction);
            PoseSample {
                tip,
                axis,
                ..pass.samples[0].clone()
            }
        })
        .into();
    pass.guide_parameters = None;
    pass
}

#[test]
fn winding_balance_uses_incoming_turns_without_changing_piece_order() {
    let passes = [
        ring(0, false),
        ring(1, false),
        ring(2, true),
        ring(3, true),
        ring(4, false),
    ];
    with_env(&plane(), |job, env| {
        let mut options = LinkOptions {
            schedule: crate::link::ScheduleOptions {
                winding_balance: Some(WindingBalance { axis: Unit3::Z }),
                ..Default::default()
            },
            ..Default::default()
        };
        let run = |options: &LinkOptions| {
            let schedule = order(&passes, job, env, options).unwrap();
            assert_eq!(pass_ids(&passes, &schedule), vec![0, 1, 2, 3, 4]);
            schedule
                .iter()
                .map(|item| item.reversed)
                .collect::<Vec<_>>()
        };
        assert_eq!(run(&options), [false; 5]);
        options.schedule.allow_reverse = true;
        assert_eq!(run(&options), [false, true, false, true, false]);
    });
}

#[test]
fn winding_balance_keeps_open_and_compensated_pieces_in_their_direction() {
    let mut open = ring(1, false);
    open.samples[4].tip += Vec3::Z;
    let mut compensated = ring(2, false);
    compensated.samples[1].tag.compensation = CompensationSide::Left;
    let passes = [ring(0, false), open, compensated, ring(3, false)];
    with_env(&plane(), |job, env| {
        let options = LinkOptions {
            schedule: crate::link::ScheduleOptions {
                allow_reverse: true,
                winding_balance: Some(WindingBalance { axis: Unit3::Z }),
                ..Default::default()
            },
            ..Default::default()
        };
        let schedule = order(&passes, job, env, &options).unwrap();
        assert_eq!(pass_ids(&passes, &schedule), vec![0, 1, 2, 3]);
        assert_eq!(
            schedule
                .iter()
                .map(|item| item.reversed)
                .collect::<Vec<_>>(),
            [false, false, false, true]
        );
    });
}

#[test]
fn depth_order_and_region_order_keep_separate_level_policies() {
    let passes = [
        row(1, 20.0, 0.0, -1.0),
        row(0, 0.0, 0.0, -1.0),
        row(3, 20.0, 0.0, 0.0),
        row(2, 0.0, 0.0, 0.0),
    ];
    for (mode, expected) in [
        (OrderingMode::AsGiven, vec![3, 1, 2, 0]),
        (OrderingMode::ByDepth, vec![2, 3, 0, 1]),
        (OrderingMode::ByRegion, vec![2, 0, 3, 1]),
    ] {
        assert_eq!(
            pass_ids(&passes, &run_order(&passes, &plane(), mode, false)),
            expected
        );
    }
}

/// A closed square loop at `depth`, `half` wide each side of the origin.
fn square(id: u32, half: f64, depth: f64) -> ResolvedPass {
    let mut pass = row(id, 0.0, 0.0, depth);
    pass.samples = [
        (1.0, 1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
        (1.0, -1.0),
        (1.0, 1.0),
    ]
    .map(|(x, y)| PoseSample {
        tip: Point3::new(half * x, half * y, depth),
        ..pass.samples[0].clone()
    })
    .into();
    pass.guide_parameters = None;
    pass
}

#[test]
fn region_order_finishes_an_island_inside_an_outer_contour_as_its_own_area() {
    // Waterline levels of an outer wall and of an island well inside it,
    // given level by level. The outer loop's box covers the island, yet the
    // cutters never meet: each area runs through its levels on its own.
    let passes: Vec<_> = (0..3)
        .flat_map(|level| {
            let depth = -f64::from(level);
            [
                square(2 * level, 10.0, depth),
                square(2 * level + 1, 1.0, depth),
            ]
        })
        .collect();
    assert_eq!(
        pass_ids(
            &passes,
            &run_order(&passes, &plane(), OrderingMode::AsGiven, false)
        ),
        vec![0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        pass_ids(
            &passes,
            &run_order(&passes, &plane(), OrderingMode::ByRegion, false)
        ),
        vec![0, 2, 4, 1, 3, 5]
    );
}

#[test]
fn depth_precedence_includes_the_interior_of_a_curved_cut() {
    let start = -Point3::X * 4.0;
    let end = Point3::X * 4.0;
    let mut shallow = piece(1, 0.0, [(start, Unit3::Z), (end, Unit3::Z)]);
    shallow.curves =
        vec![Curve3::arc_from_center(start, end, Point3::ZERO, -Unit3::Z, 1e-8).unwrap()];
    let passes = [row(0, 0.0, 4.0, -1.0), shallow];

    let steps = run_order(&passes, &plane(), OrderingMode::AsGiven, false);

    assert_eq!(pass_ids(&passes, &steps), vec![1, 0]);
}

#[test]
fn inside_and_outside_order_prefer_distance_to_each_region_centroid() {
    let passes = [
        row(0, 0.0, -0.75, 0.0),
        row(1, 0.0, 0.0, 0.0),
        row(2, 0.0, 1.0, 0.0),
    ];
    for (mode, expected) in [
        (OrderingMode::InsideOut, vec![1, 0, 2]),
        (OrderingMode::OutsideIn, vec![2, 0, 1]),
    ] {
        assert_eq!(
            pass_ids(&passes, &run_order(&passes, &plane(), mode, false)),
            expected
        );
    }
}

#[test]
fn cylinder_depth_precedence_wraps_across_the_seam() {
    let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 8.0, Unit3::Y).unwrap();
    let circumference = cylinder.period().unwrap().y;
    let row = |id, arc, depth| {
        let sample = |x| {
            let lifted = cylinder.lift(Point2::new(x, arc), depth).unwrap();
            (lifted.point, lifted.normal)
        };
        piece(id, depth, [sample(0.0), sample(1.0)])
    };
    let passes = [row(0, 0.2, -1.0), row(1, circumference - 0.2, 0.0)];
    let steps = run_order(&passes, &cylinder, OrderingMode::AsGiven, false);
    assert_eq!(pass_ids(&passes, &steps), vec![1, 0]);
}

#[test]
fn shortest_route_improves_a_scrambled_raster_at_both_thread_counts() {
    let rows: Vec<_> = [0, 7, 1, 6, 2, 5, 3, 4]
        .into_iter()
        .enumerate()
        .map(|(id, y)| row(id as u32, 0.0, f64::from(y) * 4.0, 0.0))
        .collect();
    let baseline = run_order(&rows, &plane(), OrderingMode::AsGiven, false);
    let shortest = || run_order(&rows, &plane(), OrderingMode::ShortestLink, false);
    let default = ThreadPoolBuilder::new().build().unwrap().install(shortest);
    let single = ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(shortest);
    let length = |steps: &[PieceOrder]| {
        steps
            .windows(2)
            .map(|pair| {
                let a = rows[pair[0].index].samples.last().unwrap().tip;
                let b = rows[pair[1].index].samples.first().unwrap().tip;
                a.distance(b)
            })
            .sum::<f64>()
    };
    assert_eq!(single, default);
    assert!(length(&default) < length(&baseline));
}

#[test]
fn only_allowed_unsplit_uncompensated_passes_can_reverse() {
    let chart = plane();
    let first = row(0, 0.0, 0.0, 0.0);
    let second = piece(
        1,
        0.0,
        [
            (Point3::new(9.0, 0.0, 0.0), Unit3::Z),
            (Point3::new(1.6, 0.0, 0.0), Unit3::Z),
        ],
    );
    let schedule = |first: &ResolvedPass, second: &ResolvedPass, allowed| {
        run_order(
            &[first.clone(), second.clone()],
            &chart,
            OrderingMode::ShortestLink,
            allowed,
        )
    };
    assert_eq!(
        schedule(&first, &second, true),
        vec![
            PieceOrder {
                index: 0,
                reversed: false,
                start: Start::Fixed,
            },
            PieceOrder {
                index: 1,
                reversed: true,
                start: Start::Fixed,
            },
        ]
    );
    assert!(
        schedule(&first, &second, false)
            .iter()
            .all(|step| !step.reversed)
    );
    let reversed = reverse_piece(&second);
    assert_eq!(reversed.info.direction, DirectionHint::Reverse);
    assert_eq!(reversed.samples[0].tip, second.samples[1].tip);
    assert_eq!(reversed.samples[1].tip, second.samples[0].tip);
    assert_eq!(reversed.samples[1].tag, second.samples[1].tag);
    let mut second = second;
    second.samples[1].tag.compensation = CompensationSide::Left;
    assert!(
        schedule(&first, &second, true)
            .iter()
            .all(|step| !step.reversed)
    );
    second.samples[1].tag.compensation = CompensationSide::Off;
    second.split_after = Some(SplitReason::SweepCollision);
    assert!(
        schedule(&first, &second, true)
            .iter()
            .all(|step| !step.reversed)
    );
    let mut third = row(1, 1.5, 0.0, 0.0);
    third.split_before = Some(SplitReason::SweepCollision);
    let steps = run_order(
        &[first, second, third],
        &chart,
        OrderingMode::ShortestLink,
        true,
    );
    let split: Vec<_> = steps
        .iter()
        .filter(|step| step.index >= 1)
        .copied()
        .collect();
    assert_eq!(
        split,
        vec![
            PieceOrder {
                index: 1,
                reversed: false,
                start: Start::Fixed,
            },
            PieceOrder {
                index: 2,
                reversed: false,
                start: Start::Fixed,
            },
        ]
    );
}

#[test]
fn reversing_a_piece_preserves_each_poses_axis_decision_lift_and_guide_parameter() {
    let tilted = Unit3::new(Vec3::new(0.0, 0.25, 1.0)).unwrap();
    let mut pass = piece(0, 0.0, [(Point3::Z * 0.1, Unit3::Z), (Point3::X, tilted)]);
    pass.guide_parameters = Some(vec![2.0, 3.0]);
    pass.axis_decisions = vec![
        AxisDecision {
            requested: Unit3::Z,
            after_collision: Unit3::Z,
            final_axis: Unit3::Z,
            binding: AxisPriority::Primary,
            collision_obstacle: Some(ObstacleKind::Stock),
            error_rad: 0.0,
        },
        AxisDecision {
            requested: Unit3::Z,
            after_collision: tilted,
            final_axis: tilted,
            binding: AxisPriority::CollisionAvoidance,
            collision_obstacle: Some(ObstacleKind::Fixture),
            error_rad: tilted.angle_to(&Unit3::Z),
        },
    ];
    pass.off_contact = vec![Some(0.1), None];

    let reversed = reverse_piece(&pass);

    assert_eq!(reversed.guide_parameters, Some(vec![3.0, 2.0]));
    assert_eq!(reversed.off_contact, vec![None, Some(0.1)]);
    assert_eq!(
        reversed.axis_decisions,
        vec![pass.axis_decisions[1], pass.axis_decisions[0]]
    );
    for (sample, decision) in reversed.samples.iter().zip(reversed.axis_decisions) {
        assert_eq!(sample.axis, decision.final_axis);
    }
}

#[test]
fn reversing_a_curved_piece_reverses_the_geometry_and_arriving_feeds() {
    let mut pass = piece(0, 0.0, [(Point3::X, Unit3::Z), (Point3::Y, Unit3::Z)]);
    let end = Point3::Z - Point3::X;
    let mut last = pass.samples[1].clone();
    last.tip = end;
    last.feed = Feed::PerMinute(150.0);
    pass.samples.push(last);
    pass.curves = vec![
        Curve3::arc_from_center(Point3::X, Point3::Y, Point3::ZERO, Unit3::Z, 1e-8).unwrap(),
        Curve3::helix(Point3::Y, end, Point3::ZERO, Unit3::Z, 0, 1e-8).unwrap(),
    ];

    let reversed = reverse_piece(&pass);

    assert_eq!(reversed.samples[1].feed, Feed::PerMinute(150.0));
    assert_eq!(reversed.samples[2].feed, Feed::PerMinute(100.0));
    for (curve, source) in reversed.curves.iter().zip(pass.curves.iter().rev()) {
        assert_eq!(curve.start(), source.end());
        assert_eq!(curve.end(), source.start());
        assert!(
            curve
                .point_at(curve.length() * 0.25)
                .distance(source.point_at(source.length() * 0.75))
                < 1e-12
        );
    }
}

proptest! {
    #[test]
    fn ready_endpoint_index_agrees_with_an_unpruned_search(
        rows in prop::collection::vec((-6i32..7, -6i32..7, -2i32..3, any::<bool>(), any::<bool>()), 1..40),
        target in (-6i32..7, -6i32..7, -2i32..3),
    ) {
        let point = Point3::new(f64::from(target.0), f64::from(target.1), f64::from(target.2));
        let pieces: Vec<_> = rows.iter().enumerate().map(|(i, &(x, y, z, reversible, _))| {
            let start = Point3::new(f64::from(x), f64::from(y), f64::from(z));
            Piece {
                pass: i as u32,
                depth: 0.0,
                ends: [start, start + Point3::X],
                reversible,
            }
        }).collect();
        let priority: Vec<_> = (0..pieces.len()).rev().collect();
        let mut tree = ReadyEndpoints::new(&pieces, &priority);
        let mut active: Vec<_> = rows.iter().map(|row| row.4).collect();
        for (i, &ready) in active.iter().enumerate() {
            tree.mark(i, ready);
        }
        let brute = |active: &[bool]| {
            pieces.iter().enumerate().filter(|(i, _)| active[*i]).flat_map(|(i, p)| {
                (0..(1 + usize::from(p.reversible))).map({
                    let priority = &priority;
                    move |direction| (point.distance(p.ends[direction]), ((priority[i], i), direction == 1))
                })
            }).min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))).map(|candidate| candidate.1)
        };
        prop_assert_eq!(tree.nearest(point), brute(&active));
        for i in 0..active.len() {
            active[i] = !active[i];
            tree.mark(i, active[i]);
            prop_assert_eq!(tree.nearest(point), brute(&active));
        }
    }

    #[test]
    fn every_overlap_keeps_the_shallower_cut_first(
        rows in prop::collection::vec((-12i32..13, -12i32..13, -4i32..1), 1..25),
    ) {
        let passes: Vec<_> = rows.iter().enumerate().map(|(i, &(x, y, z))| {
            row(i as u32, f64::from(x) * 0.25, f64::from(y) * 0.25, f64::from(z))
        }).collect();
        for mode in [
            OrderingMode::AsGiven,
            OrderingMode::ShortestLink,
            OrderingMode::ByDepth,
            OrderingMode::ByRegion,
            OrderingMode::InsideOut,
            OrderingMode::OutsideIn,
        ] {
            let steps = run_order(&passes, &plane(), mode, true);
            let mut sequence = vec![usize::MAX; passes.len()];
            for (time, step) in steps.iter().enumerate() {
                prop_assert_eq!(sequence[step.index], usize::MAX);
                sequence[step.index] = time;
            }
            prop_assert!(sequence.iter().all(|&time| time != usize::MAX));
            for (i, &(x, y, z)) in rows.iter().enumerate() {
                for (j, &(other_x, other_y, other_z)) in rows.iter().enumerate() {
                    // Independent capsule test: the parallel centerlines are
                    // six quarters long, and their two radii add to four.
                    let dx = ((x - other_x).abs() - 6).max(0);
                    let dy = y - other_y;
                    if z > other_z && dx * dx + dy * dy <= 16 {
                        prop_assert!(sequence[i] < sequence[j], "mode {:?}, pieces {} and {}", mode, i, j);
                    }
                    if mode == OrderingMode::ByDepth && z > other_z {
                        prop_assert!(sequence[i] < sequence[j]);
                    }
                }
            }
        }
    }
}

#[test]
fn draft_preserves_reversed_axes_and_boundaries_even_if_linking_fails() {
    use crate::link::{CutClearance, Owed, StandardLinker};
    let passes = [ring(0, false), ring(1, false)];
    with_env(&plane(), |job, env| {
        let mut options = LinkOptions::default();
        options.schedule.allow_reverse = true;
        options.schedule.winding_balance = Some(WindingBalance { axis: Unit3::Z });
        let seen = std::sync::OnceLock::new();
        let report = |pieces: &[ResolvedPass]| {
            assert!(seen.set(pieces.to_vec()).is_ok());
        };
        let base = StandardLinker::new(options, None);
        let linker = base.with_draft_geometry(&report);
        let resolved = CutClearance::Resolved {
            prepared_contacts: &[],
            owed: Owed {
                scene: false,
                avoid: false,
            },
            shortcuts: false,
        };
        let mut probe = base.options().clone();
        probe.runtime.entry_probe = Some(Default::default());
        let _ = StandardLinker::new(probe, None)
            .with_draft_geometry(&report)
            .link_pieces(&passes, job, env, resolved);
        let _ = linker
            .with_local_stock()
            .link_pieces(&passes, job, env, resolved);
        let _ = linker.link_pieces(&passes, job, env, CutClearance::OnPreviewPath);
        let _ = linker.link_pieces(&passes, job, env, CutClearance::Unchecked);
        assert!(seen.get().is_none());
        let result = linker.link_pieces(&passes, job, env, resolved);
        let draft = seen.get().expect("ordered draft");
        assert_eq!(draft.len(), 2);
        for (i, p) in draft.iter().enumerate() {
            assert_eq!(p.info.id, i as u32);
            assert_eq!(p.samples.len(), 5);
            for (j, s) in p.samples.iter().enumerate() {
                let expected = &passes[i].samples[if i == 0 { j } else { 4 - j }];
                assert_eq!((s.tip, s.axis), (expected.tip, expected.axis));
            }
        }
        let refusal = result.err().expect("link refusal after scheduling");
        let plain = base.link_pieces(&passes, job, env, resolved).err().unwrap();
        assert_eq!(refusal.stage, Stage::Linking);
        assert_eq!(
            (refusal.kind, refusal.location),
            (plain.kind, plain.location)
        );
    });
}

fn with_positions(
    passes: &[ResolvedPass],
    mode: OrderingMode,
    start: Option<Point3>,
    end: Option<Point3>,
) -> Vec<PieceOrder> {
    with_env(&plane(), |job, env| {
        let mut options = LinkOptions::default();
        options.schedule.ordering = mode;
        options.schedule.preferred_start = start;
        options.schedule.preferred_end = end;
        let (ordinary, mut regions) = scheduled(passes, job, env, &options).unwrap();
        positioned(&ordinary, job, env, &options, &mut regions)
            .unwrap()
            .unwrap_or(ordinary.steps)
    })
}

#[test]
fn positioned_joint_picks_choose_distinct_contacts_without_reversing() {
    use chipwise_toolpath::Contact;
    let mut passes = [
        row(1, 0., 0., 0.),
        row(2, 10., 0., 0.),
        row(3, 15., 0., 0.),
        row(4, 25., 0., 0.),
    ];
    // Piece 2 is closest at both ends. Losing its start costs 1 mm,
    // losing its end costs 5 mm. The nearest tip points to another row.
    let p = Point3::new(15., 1., 0.);
    passes[1].samples[0].contact = Some(Contact {
        point: p,
        normal: Unit3::Z,
    });
    let end = endpoint(&passes[1], false);
    for mode in [
        OrderingMode::ByDepth,
        OrderingMode::ShortestLink,
        OrderingMode::ContinuousRows,
    ] {
        let steps = with_positions(&passes, mode, Some(p), Some(end));
        assert_eq!(pass_ids(&passes, &steps), [3, 1, 4, 2]);
        assert!(steps.iter().all(|s| !s.reversed));
        let only_start = with_positions(&passes, mode, Some(p), None);
        assert_eq!(only_start[0].index, 1);
    }
    for mode in [OrderingMode::AsGiven, OrderingMode::AsPrepared] {
        let steps = with_positions(&passes, mode, Some(p), Some(end));
        assert_eq!(pass_ids(&passes, &steps), [1, 2, 3, 4]);
    }
}

#[test]
fn positioned_respects_regions_sections_depth_and_material_entry() {
    let mut passes = [row(0, 0., 0., 0.), row(1, 0., 0.75, 0.), row(2, 0., 5., 0.)];
    let target = Some(endpoint(&passes[2], true));
    let placed = |passes: &[ResolvedPass], mode| {
        pass_ids(passes, &with_positions(passes, mode, target, None))
    };
    assert_eq!(placed(&passes, OrderingMode::ByRegion), [1, 0, 2]);
    assert_eq!(placed(&passes, OrderingMode::ByDepth), [2, 0, 1]);
    passes[2].info.depth = -0.5;
    assert_eq!(placed(&passes, OrderingMode::ByDepth), [1, 0, 2]);
    passes[2].info.depth = 0.;
    passes[2].info.section = Some(crate::pattern::PassSection::BoundaryCleanup);
    assert_eq!(placed(&passes, OrderingMode::ByDepth), [1, 0, 2]);
    passes[1].info.prepared_entry = true;
    assert_eq!(placed(&passes, OrderingMode::ByDepth), [0, 1, 2]);
    passes[1].info.prepared_entry = false;
    passes[1].info.wear = Some(CompensationSide::Left);
    assert_eq!(placed(&passes, OrderingMode::ByDepth), [0, 1, 2]);
}

#[test]
fn positioned_respects_split_precedence_in_both_directions_and_cancels() {
    let mut passes = [
        row(0, 0., 0., 0.),
        row(1, 10., 0., 0.),
        row(1, 1., 0., 0.),
        row(2, 11., 0., 0.),
    ];
    passes[1].split_after = Some(SplitReason::SweepCollision);
    passes[2].split_before = Some(SplitReason::SweepCollision);
    let start = Some(endpoint(&passes[2], true));
    let end = Some(endpoint(&passes[1], false));
    let steps = with_positions(&passes, OrderingMode::ByDepth, start, end);
    assert_eq!(
        steps.iter().map(|s| s.index).collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
    with_env(&plane(), |job, env| {
        let mut options = LinkOptions::default();
        options.schedule.ordering = OrderingMode::ByDepth;
        options.schedule.preferred_start = start;
        let (ordinary, mut regions) = scheduled(&passes, job, env, &options).unwrap();
        env.cancellation.cancel();
        let error = positioned(&ordinary, job, env, &options, &mut regions).unwrap_err();
        assert!(matches!(error.kind, PlanErrorKind::Cancelled));
    });
}

#[test]
fn positioned_inclined_arc_keeps_both_directed_subarcs_and_their_guide() {
    use crate::link::seam;
    let rotation = DQuat::from_rotation_x(0.67) * DQuat::from_rotation_y(-0.91);
    let center = Point3::new(-7., 3., 5.);
    let normal = Unit3::new(rotation * Vec3::Z).unwrap();
    let from = center + rotation * (4. * Vec3::X);
    let target = center + rotation * Vec3::new(0., -6., 2.);
    let expected = center + rotation * (-4. * Vec3::Y);
    let mut pass = piece(1, 0., [(from, normal); 2]);
    pass.curves = vec![Curve3::arc_from_center(from, from, center, normal, 1e-8).unwrap()];
    pass.guide_parameters = Some(vec![1., 9.]);
    pass.samples[1].feed = Feed::PerMinute(254.);
    let moved = seam::preferred(&pass, None, Some(target)).unwrap();
    let [tail, head] = moved.curves.as_slice() else {
        panic!("expected a single split")
    };
    assert!(tail.start().distance(expected) < 1e-9);
    assert_eq!(
        (tail.end(), head.start(), head.end()),
        (from, from, tail.start())
    );
    assert!((tail.sweep().unwrap() - FRAC_PI_2).abs() < 1e-10);
    assert!((head.sweep().unwrap() - 3. * FRAC_PI_2).abs() < 1e-10);
    for subarc in &moved.curves {
        assert!(
            matches!(*subarc, Curve3::Arc {center: c, normal: n, ..} if c == center && n == normal)
        );
    }
    let params = moved.guide_parameters.unwrap();
    assert!((params[0] - 7.).abs() < 1e-9 && params[0] == params[2]);
    assert!(
        moved
            .samples
            .iter()
            .all(|s| s.axis == normal && s.feed == pass.samples[1].feed)
    );
    assert!(seam::preferred(&pass, Some(from), None).is_none());
    pass.split_after = Some(SplitReason::SweepCollision);
    assert!(seam::preferred(&pass, Some(target), None).is_none());
}

#[test]
fn positioned_single_loop_serves_both_picks_without_inventing_contact() {
    use crate::link::seam;
    let mut pass = row(1, 0., 0., 0.);
    let points = [
        Point3::ZERO,
        10. * Point3::X,
        Point3::new(10., 5., 0.),
        5. * Point3::Y,
        Point3::ZERO,
    ];
    pass.samples = points
        .into_iter()
        .map(|tip| PoseSample {
            tip,
            contact: Some(chipwise_toolpath::Contact {
                point: tip,
                normal: Unit3::Z,
            }),
            ..pass.samples[0].clone()
        })
        .collect();
    pass.guide_parameters = None;
    // Distances in the XZ plane unfold to the crossing of (2,1) to
    // (8,-2) at x=4. The outbound cut continues along positive X.
    let start = Point3::new(2., 0., 1.);
    let end = Point3::new(8., 0., 2.);
    let moved = seam::preferred(&pass, Some(start), Some(end)).unwrap();
    assert_eq!(moved.samples[0].tip, 4. * Point3::X);
    assert_eq!(moved.samples.last().unwrap().tip, 4. * Point3::X);
    assert_eq!(moved.samples[0].contact, None);
    assert_eq!(moved.samples.last().unwrap().contact, None);
    assert_eq!(
        moved.samples[1..5]
            .iter()
            .map(|s| s.tip)
            .collect::<Vec<_>>(),
        &points[1..]
    );
    pass.samples.pop();
    assert!(seam::preferred(&pass, Some(start), Some(end)).is_none());
}

#[test]
fn positioned_orders_free_loops_by_the_reachable_seam() {
    use crate::link::seam;
    let mut circle = piece(1, 0., [(10. * Point3::X, Unit3::Z); 2]);
    circle.curves = vec![
        Curve3::arc_from_center(
            circle.samples[0].tip,
            circle.samples[0].tip,
            Point3::ZERO,
            Unit3::Z,
            1e-8,
        )
        .unwrap(),
    ];
    let passes = [row(0, 0., 9., 0.), circle];
    with_env(&plane(), |job, env| {
        let mut options = LinkOptions::default();
        options.schedule.ordering = OrderingMode::ByDepth;
        options.schedule.allow_reseam = true;
        options.schedule.preferred_start = Some(10. * Point3::Y);
        let (mut ordinary, mut regions) = scheduled(&passes, job, env, &options).unwrap();
        assert_eq!(
            positioned(&ordinary, job, env, &options, &mut regions).unwrap(),
            None
        );
        seam::mark_loops(&passes, &mut ordinary.steps);
        let proposal = positioned(&ordinary, job, env, &options, &mut regions)
            .unwrap()
            .unwrap();
        assert_eq!(pass_ids(&passes, &proposal), [1, 0]);
        assert!(proposal[0].movable_start());
    });
}

#[test]
fn row_covers_only_reorder_same_guide_pieces_across_a_marked_gap() {
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.69)] {
        let axis = Unit3::new(tilt * Vec3::Z).unwrap();
        let row = |id, y, ax, bx| {
            piece(
                id,
                0.,
                [
                    (tilt * Point3::new(ax, y, 0.), axis),
                    (tilt * Point3::new(bx, y, 0.), axis),
                ],
            )
        };
        let mut passes = vec![row(4, 0., 0., 6.), row(5, 0.5, 6., 0.), row(4, 1., 0., 6.)];
        passes[1].info.direction = DirectionHint::Reverse;
        with_env(&plane(), |job, env| {
            let mut options = LinkOptions::default();
            options.stock.linking = crate::link::StockLinking::Incoming;
            options.schedule.ordering = OrderingMode::ContinuousRows;
            options.transfers.cutting_step_max_length = 0.7;
            options.transfers.row_turn_extension = Some(0.4);
            let placed = |passes: &[ResolvedPass]| {
                let (schedule, _) = scheduled(passes, job, env, &options).unwrap();
                let ordinary: Vec<_> = schedule.steps.iter().map(|item| item.index).collect();
                assert_eq!(ordinary, [0, 1, 2]);
                rows::candidates(&schedule, &options, job, env)
                    .unwrap()
                    .iter()
                    .map(|cover| cover.steps.iter().map(|step| step.index).collect())
                    .collect::<Vec<Vec<_>>>()
            };
            assert_eq!(placed(&passes), [vec![0, 1, 2]]);
            passes[0].split_after = Some(SplitReason::SlopeLimit);
            assert_eq!(placed(&passes), [vec![0, 1, 2]]);
            passes[2].split_before = Some(SplitReason::OutsideContainment);
            assert_eq!(placed(&passes), [vec![0, 1, 2], vec![2, 1, 0]]);
        });
    }
}

#[test]
fn complete_order_rejects_missing_repeated_foreign_and_unoffered_occurrences() {
    let mut obligations = Obligations::new(3);
    obligations.edge(0, 2);
    let head = PieceOrder {
        index: 0,
        reversed: false,
        start: Start::Fixed,
    };
    let middle = PieceOrder {
        index: 1,
        reversed: true,
        ..head
    };
    let tail = PieceOrder { index: 2, ..head };
    let accepts = |steps: &[PieceOrder]| {
        obligations
            .accepts(
                steps,
                |step| step == [head, middle, tail][step.index],
                |_, _| true,
                || Ok(()),
            )
            .unwrap()
    };
    assert!(accepts(&[head, middle, tail]));
    assert!(accepts(&[middle, head, tail]));
    assert!(!accepts(&[head, middle]));
    assert!(!accepts(&[head, middle, head]));
    assert!(!accepts(&[head, middle, PieceOrder { index: 3, ..tail }]));
    assert!(!accepts(&[tail, middle, head]));
    assert!(!accepts(&[
        head,
        PieceOrder {
            reversed: false,
            ..middle
        },
        tail
    ]));
}

#[test]
fn interruption_during_an_alternative_cannot_publish_an_earlier_result() {
    use crate::link::routes;
    let passes = [row(0, 0., 0., 0.), row(1, 3., 0., 0.), row(2, 5., 0., 0.)];
    with_env(&plane(), |job, env| {
        let mut policy = LinkOptions::default();
        policy.schedule.ordering = OrderingMode::ShortestLink;
        let (schedule, mut regions) = scheduled(&passes, job, env, &policy).unwrap();
        let check = || env.cancellation.check(&job.op, Stage::Linking);
        let mut count = 0;
        let result = routes::choose(
            &schedule,
            &mut regions,
            &[],
            None,
            &policy,
            false,
            check,
            |_| {
                count += 1;
                if count == 2 {
                    env.cancellation.cancel();
                }
                Err(PlanError::new(
                    &job.op,
                    Stage::Linking,
                    None,
                    PlanErrorKind::NoAdmissibleEntry,
                    "blocked approach",
                ))
            },
        );
        assert_eq!(count, 2);
        assert_eq!(result.unwrap_err().kind, PlanErrorKind::Cancelled);
    });
}

#[test]
fn stock_front_order_constrains_only_dependent_visits_and_every_retry() {
    let mut passes = [
        row(80, 0., 0., -1.),
        row(10, 0., 0.2, -1.),
        row(20, 20., 0., -1.),
        row(30, 0., 0.4, -1.),
    ];
    // IDs and proximity favour the later stock front. The last two
    // strokes are independent by position and by shared front respectively.
    for (p, front) in passes.iter_mut().zip([0, 1, 2, 0]) {
        p.info.stock_front = Some(front);
    }
    with_env(&plane(), |job, env| {
        for ordering in [
            OrderingMode::ByRegion,
            OrderingMode::ByDepth,
            OrderingMode::ShortestLink,
        ] {
            let mut options = LinkOptions::default();
            options.schedule.ordering = ordering;
            let (schedule, _) = scheduled(&passes, job, env, &options).unwrap();
            let sequence = pass_ids(&passes, &schedule.steps);
            let at = |id| sequence.iter().position(|&p| p == id).unwrap();
            assert!(
                at(80) < at(10) && at(30) < at(10),
                "{ordering:?} {sequence:?}"
            );
            let accepts = |indices: [usize; 4]| {
                let trial = indices.map(|index| PieceOrder {
                    index,
                    reversed: false,
                    start: Start::Fixed,
                });
                schedule
                    .obligations
                    .accepts(&trial, |_| true, |_, _| true, || Ok(()))
                    .unwrap()
            };
            assert!(accepts([0, 3, 1, 2]));
            assert!(accepts([2, 3, 0, 1]));
            assert!(!accepts([0, 1, 3, 2]));
            assert!(!accepts([3, 1, 0, 2]));
        }
    });
}
