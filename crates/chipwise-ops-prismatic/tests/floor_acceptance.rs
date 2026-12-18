//! Acceptance for generated floor finish paths on reproducible rough stock.

use std::time::Instant;

use chipwise_camcore::{
    axis::{Fixed, MachineAdmissible},
    chart::PlaneChart,
    link::{LeadLog, LeadSelection, LeadShape, LeadStyle, LinkOptions, StandardLinker},
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanOptions, Projection},
    select::{Selection, Target},
};
use chipwise_contact::ClearanceScene;
use chipwise_dexel::stock::{Settings, StockShape};
use chipwise_gcode::contract::SegmentKind;
use chipwise_geom::{Curve3, Rigid, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::floor::{
    FloorDirection, FloorFinish, FloorOpeningMode, FloorOptions, FloorPattern,
};
use chipwise_sim::motion::interpret_with_kinematics;
use chipwise_stockview::{CommitOptions, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{Feed, MoveKind, Span};

use chipwise_camcheck::{
    Case, CaseReport, Error, L4Options, Operation, RunOptions, Tier,
    coupon::floor::{Coupon, coupon},
    posted::post_case,
    run_case, run_case_with_l4,
};

#[test]
fn floor_fixtures_plan_deterministically_with_budget() {
    let pool = |num_threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(num_threads)
            .build()
            .unwrap()
    };
    let single = pool(1);
    let parallel = pool(4);
    for kind in Coupon::ALL {
        let case = coupon(kind).unwrap();
        let (finish, seconds) = single.install(|| replan(&case, kind)).unwrap();
        let (again, parallel_seconds) = parallel.install(|| replan(&case, kind)).unwrap();
        eprintln!(
            "{} finish plan {seconds:.6} s (1 thread), {parallel_seconds:.6} s (4 threads)",
            case.id
        );
        assert_eq!(finish, again, "{} planning changed", case.id);
        let mut depths = Vec::new();
        let mut entries = 0;
        let mut stay_down = 0;
        let mut cut_seconds = 0.0;
        let mut entry_seconds = 0.0;
        let mut total_seconds = 0.0;
        for span in &finish.path.spans {
            if let Span::ConstantAxis { moves, .. } = span {
                for motion in moves {
                    let feed = match motion.feed {
                        Feed::PerMinute(feed) => feed,
                        Feed::Rapid => 3000.0,
                        _ => panic!("expected a programmed feed"),
                    };
                    let seconds = 60.0 * motion.curve.length() / feed;
                    total_seconds += seconds;
                    match motion.kind {
                        MoveKind::Cut => {
                            depths.push(motion.curve.end().z);
                            cut_seconds += seconds;
                        }
                        MoveKind::Ramp | MoveKind::Plunge => {
                            entries += 1;
                            entry_seconds += seconds;
                        }
                        MoveKind::Lead
                            if (motion.curve.start().z - motion.curve.end().z).abs() < 1e-9 =>
                        {
                            stay_down += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(entries > 0, "{} has 0.4 mm of axial stock to cut", case.id);
        assert!(stay_down > 0, "{} should connect passes at depth", case.id);
        eprintln!(
            "{} cycle at programmed feeds: {entry_seconds:.2} s entries in {total_seconds:.2} s total, {cut_seconds:.2} s cutting",
            case.id
        );
        // The island breaks the rows into short pieces beside its fillet
        // and the wall, each entered on its own. They are entered by a
        // straight drop to the skin; a ramp from the top of the blank for
        // each took 80 s of this coupon's 118 s (#208).
        assert!(
            entry_seconds < 0.5 * cut_seconds,
            "{} spends {entry_seconds:.1} s entering against {cut_seconds:.1} s cutting",
            case.id
        );
        depths.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        let expected = match kind {
            Coupon::FilletedIsland => &[-1.5][..],
            Coupon::TwoLevels => &[-0.85, -1.9][..],
        };
        assert_eq!(depths.len(), expected.len(), "{}: {depths:?}", case.id);
        assert!(
            depths
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-9)
        );
        if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
            assert!(
                seconds.max(parallel_seconds) <= 5.0,
                "{}: finish plan exceeds 5 s",
                case.id
            );
        }
    }
}

#[test]
fn floor_fixtures_replay_canonical_and_linuxcnc() {
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        case.operations[1] = replan(&case, kind).unwrap().0;
        let report = run_case(&case, &RunOptions::default()).unwrap();
        assert_eq!(report.mutations.len(), 2);
        accepted(&report);
        let options = RunOptions {
            run_mutations: false,
            ..RunOptions::default()
        };
        let l4 = L4Options {
            dialect: "linuxcnc-tcp",
            ..L4Options::new("xyz")
        };
        accepted(&run_case_with_l4(&case, &options, l4).unwrap());
    }
}

#[test]
fn island_merge_uses_the_final_link_policy() {
    let case = coupon(Coupon::FilletedIsland).unwrap();
    let options = coupon_options(Coupon::FilletedIsland);
    let short_merge = |path: &Operation| {
        path.path.spans.iter().find_map(|span| {
            let Span::ConstantAxis { moves, .. } = span else {
                return None;
            };
            moves.iter().find_map(|motion| {
                let from = motion.curve.start();
                let to = motion.curve.end();
                (motion.kind == MoveKind::Lead
                    && (from.z + 1.5).abs() < 1e-8
                    && (to.z + 1.5).abs() < 1e-8
                    && (from.y - 2.7).abs() < 1e-8
                    && (to.y - 3.6).abs() < 1e-8
                    && from.x < 0.
                    && to.x < 0.)
                    .then(|| motion.curve.length())
            })
        })
    };
    let (ordinary, _) = replan(&case, Coupon::FilletedIsland).unwrap();
    let length = short_merge(&ordinary).expect("the shorter lead around the island");
    for (cap, retract, connected) in [
        (0., false, false),
        (length - 0.001, false, false),
        (length, false, true),
        (length + 0.001, false, true),
        (length + 1., true, false),
    ] {
        let (finish, _) = replan_with_links(&case, options, false, |links| {
            links.transfers.max_stay_down_distance = Some(cap);
            links.transfers.full_retract_between_pieces = retract;
        })
        .unwrap();
        assert_eq!(
            short_merge(&finish).is_some(),
            connected,
            "{cap}, retract={retract}"
        );
        let floor_cuts = finish
            .path
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|move_| move_.kind == MoveKind::Cut)
            .count();
        assert!(floor_cuts > 0);
    }
}

/// A lead set on a floor finish, offered as the flat finish offers it: the
/// lead, the same lead on a vertical arc from above the floor stock, then
/// none. Each horizontal lead arc joins its pass at a floor level, every end
/// that went without the lead set says why, and replay finds no gouge. Zigzag
/// rows that end against walls and offset loops on two levels take it alike.
#[test]
fn floor_leads_join_passes_at_the_floor_or_say_why_not() {
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        let lead = LeadShape {
            radius: 0.5,
            sweep: std::f64::consts::FRAC_PI_2,
            line_length: 0.0,
            perpendicular: false,
            vertical_radius: 0.0,
        };
        let log = LeadLog::default();
        let (finish, _) = replan_with_links(&case, coupon_options(kind), false, |links| {
            let styles = vec![
                LeadStyle::Shape(lead),
                LeadStyle::Shape(LeadShape {
                    vertical_radius: 0.5,
                    ..lead
                }),
                LeadStyle::None,
            ];
            links.leads.inbound = styles.clone();
            links.leads.outbound = styles;
            links.leads.cutting = true;
            links.runtime.lead_log = Some(log.clone());
        })
        .unwrap();
        let pieces = log.pieces();
        let mut taken = 0;
        for piece in &pieces {
            for (used, blocked) in [
                (piece.lead_in, piece.lead_in_blocked),
                (piece.lead_out, piece.lead_out_blocked),
            ] {
                match used {
                    LeadSelection::Style { scale, .. } => {
                        taken += 1;
                        assert!(scale == 1.0 || blocked.is_some(), "{piece:?}");
                    }
                    _ => assert!(blocked.is_some(), "{} {piece:?}", case.id),
                }
            }
        }
        let floors = match kind {
            Coupon::FilletedIsland => &[-1.5][..],
            Coupon::TwoLevels => &[-0.85, -1.9][..],
        };
        let mut arcs = 0;
        for span in &finish.path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            for motion in moves.iter().filter(|m| m.kind == MoveKind::Lead) {
                let (from, to) = (motion.curve.start(), motion.curve.end());
                if matches!(motion.curve, Curve3::Arc { .. }) && (from.z - to.z).abs() < 1e-9 {
                    assert!(
                        floors.iter().any(|z| (z - from.z).abs() < 1e-9),
                        "{}: a lead arc at Z{}",
                        case.id,
                        from.z
                    );
                    arcs += 1;
                }
            }
        }
        eprintln!(
            "{}: {} pieces, {taken} ends on their lead, {arcs} floor lead arcs",
            case.id,
            pieces.len()
        );
        assert!(taken > 0 && arcs > 0, "{}", case.id);
        case.operations[1] = finish;
        accepted(&run_case(&case, &RunOptions::default()).unwrap());
    }
}

#[test]
fn parallel_one_way_posts_only_straight_strokes_before_optional_boundary_cleanup() {
    for boundary_cleanup in [false, true] {
        let mut case = coupon(Coupon::FilletedIsland).unwrap();
        let options = FloorOptions {
            stepover_mm: 1.0,
            floor_allowance_mm: 0.0,
            wall_allowance_mm: 0.0,
            direction: FloorDirection::Climb,
            detect_z: None,
            pattern: FloorPattern::Parallel {
                angle_rad: Some(0.0),
                zigzag: false,
            },
            boundary_cleanup,
            opening_mode: FloorOpeningMode::Keep,
        };
        // The enclosed coupon has no forward entry below the stock skin, so
        // each stroke is entered by a straight drop beside the wall. The
        // rows were refused before a cutter this small could drop (#208).
        let (entered, _) = replan_with_options(&case, options, false).unwrap();
        let mut drops = 0;
        for span in &entered.path.spans {
            if let Span::ConstantAxis { moves, .. } = span {
                for drop in moves.iter().filter(|m| m.kind == MoveKind::Plunge) {
                    let (from, to) = (drop.curve.start(), drop.curve.end());
                    assert_eq!((from.x, from.y), (to.x, to.y));
                    assert!(from.z > to.z);
                    drops += 1;
                }
            }
        }
        assert!(drops > 1);
        // Use a stock slab below the cut to exercise the posted strokes
        // and the optional cleanup with ideal cleared entry openings.
        case.operations[1] = replan_with_options(&case, options, true).unwrap().0;
        let posted = post_case(
            &case,
            L4Options {
                dialect: "linuxcnc-tcp",
                ..L4Options::new("xyz")
            },
        )
        .unwrap();
        let program = &posted.program;
        let line_number = |comment| {
            program
                .text
                .lines()
                .position(|line| line == comment)
                .map(|i| i + 1)
        };
        let finish = line_number("(OP 2: finish-floor)").unwrap();
        let cleanup = line_number("(PASS: Boundary cleanup)");
        assert_eq!(cleanup.is_some(), boundary_cleanup);
        let machine = posted.machine.kinematics(&posted.setup).unwrap();
        let decoded = interpret_with_kinematics(
            &program.text,
            &program.machine_config,
            machine.as_ref(),
            &program.gauge_lengths,
        );
        let mut straight_strokes = 0;
        let mut cleanup_moves = 0;
        for segment in decoded.segments.iter().filter(|segment| {
            segment.line > finish
                && (segment.start_work[2] + 1.5).abs() < 1e-6
                && (segment.end_work[2] + 1.5).abs() < 1e-6
        }) {
            let dx = segment.end_work[0] - segment.start_work[0];
            let dy = segment.end_work[1] - segment.start_work[1];
            if cleanup.is_some_and(|line| segment.line > line) {
                cleanup_moves += usize::from(dy.abs() > 1e-6 || segment.arc.is_some());
                continue;
            }
            assert_eq!(segment.kind, SegmentKind::Feed, "line {}", segment.line);
            assert!(segment.spline.is_none(), "line {}", segment.line);
            assert!(dx < 0.0 && dy.abs() < 1e-6, "line {}", segment.line);
            straight_strokes += 1;
        }
        assert!(straight_strokes > 1);
        assert_eq!(cleanup_moves > 0, boundary_cleanup);
    }
}

#[test]
#[ignore = "Full tier fine-grid replay"]
fn floor_fixtures_replay_full() {
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        case.operations[1] = replan(&case, kind).unwrap().0;
        let report = run_case(
            &case,
            &RunOptions {
                tier: Tier::Full,
                ..RunOptions::default()
            },
        )
        .unwrap();
        assert_eq!(report.mutations.len(), 2);
        accepted(&report);
    }
}

fn accepted(report: &CaseReport) {
    let failed = report
        .gates
        .iter()
        .filter(|gate| !gate.pass)
        .collect::<Vec<_>>();
    let mutations = report
        .mutations
        .iter()
        .filter(|mutation| !mutation.passed)
        .collect::<Vec<_>>();
    if let Some(metrics) = &report.metrics {
        let floor = &metrics.per_operation["finish-floor"].faces;
        let leftover = floor
            .iter()
            .map(|(name, metric)| (name, metric.leftover_max_mm))
            .collect::<Vec<_>>();
        eprintln!(
            "{} {:?}/{:?} at {:.3} mm: gouge {:.5} mm, floor leftover {leftover:?}, {} collisions",
            report.case_id,
            report.tier,
            report.level,
            report.spacing_mm,
            metrics.gouge_max_mm,
            metrics.collisions.len(),
        );
    }
    assert!(
        report.passed,
        "{} {:?}: {failed:?}, {mutations:?}",
        report.case_id, report.level
    );
}

fn replan(case: &Case, kind: Coupon) -> Result<(Operation, f64), Error> {
    replan_with_options(case, coupon_options(kind), false)
}

fn coupon_options(kind: Coupon) -> FloorOptions {
    FloorOptions {
        stepover_mm: 0.9,
        floor_allowance_mm: 0.0,
        wall_allowance_mm: 0.0,
        direction: FloorDirection::Climb,
        detect_z: None,
        pattern: match kind {
            Coupon::FilletedIsland => FloorPattern::Parallel {
                angle_rad: Some(0.0),
                zigzag: true,
            },
            Coupon::TwoLevels => FloorPattern::Offset { inside_out: true },
        },
        boundary_cleanup: false,
        opening_mode: FloorOpeningMode::Keep,
    }
}

fn replan_with_options(
    case: &Case,
    options: FloorOptions,
    precleared: bool,
) -> Result<(Operation, f64), Error> {
    replan_with_links(case, options, precleared, |_| {})
}

fn replan_with_links(
    case: &Case,
    options: FloorOptions,
    precleared: bool,
    links: impl FnOnce(&mut LinkOptions),
) -> Result<(Operation, f64), Error> {
    let error = |err: &dyn std::fmt::Display| Error::Invalid(format!("{}: {err}", case.id));
    let finish = &case.operations[1];
    let tool = &finish.path.tool;
    let assembly = case.tool(&tool.0).expect("coupon finish tool").assembly()?;
    let preparation = &case.operations[0].path;
    let mut tools = ToolTable::new();
    tools.insert(
        preparation.tool.clone(),
        case.tool(&preparation.tool.0)
            .expect("coupon roughing tool")
            .assembly()?,
    );
    let budget = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Cylinder {
        start,
        mut end,
        radius,
    } = case.stock
    else {
        unreachable!("floor coupon uses a cylindrical blank")
    };
    if precleared {
        end[2] = -1.7;
    }
    let stock = DexelStock::new(
        StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
        Settings {
            spacing: Some(0.10),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .map_err(|err| error(&err))?;
    let stock = if precleared {
        stock
    } else {
        stock
            .commit(
                preparation,
                &tools,
                CommitOptions {
                    budget,
                    ..CommitOptions::default()
                },
            )
            .map_err(|err| error(&err))?
    };
    if let Some(collision) = stock
        .last_commit()
        .and_then(|record| record.collisions.first())
    {
        return Err(Error::Invalid(format!(
            "{}: reference roughing collision {collision:?}",
            case.id
        )));
    }
    let machine = profiles::named("xyz").map_err(|err| error(&err))?;
    let setup = Setup::default();
    let chart = PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).map_err(|err| error(&err))?,
    );
    let mut scene = ClearanceScene::new();
    scene
        .add_part("coupon", &case.part, 0.0, 0.0)
        .map_err(|err| error(&err))?;
    for fixture in &case.fixtures {
        scene
            .add_mesh(
                &fixture.name,
                chipwise_contact::ObstacleKind::Fixture,
                &fixture.mesh,
                0.0,
            )
            .map_err(|err| error(&err))?;
    }
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: scene.part_bvh(&case.part).expect("registered part"),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        tolerance: budget,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let pattern = FloorFinish::new(options);
    let job = OpInput {
        op: finish.path.op.clone(),
        tool: tool.clone(),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &Fixed(Unit3::Z),
        projection: Projection::CheckOnlyAnalytic,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 450.0,
            lead: 180.0,
            plunge: 120.0,
            ramp: 180.0,
            link: 180.0,
            retract: 300.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let selection = Selection {
        target: Target::Faces(
            finish
                .target_faces
                .iter()
                .flat_map(|name| case.face_sets[name].iter().copied())
                .collect(),
        ),
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    // The 0.40 mm preparation skin can occupy a partial dexel cell.
    let mut link_options = pattern.link_options(0.50, 0.50);
    links(&mut link_options);
    let linker = StandardLinker::new(link_options, Some(&stock));
    let plan_options = PlanOptions {
        local_stock_bounds: true,
        ..PlanOptions::default()
    };
    let start = Instant::now();
    let mut path =
        pipeline::plan_with_options(&selected.as_input(), &mut env, &linker, &plan_options)
            .map_err(|err| error(&err))?
            .path;
    let elapsed = start.elapsed().as_secs_f64();
    path.spans.insert(0, finish.path.spans[0].clone());
    Ok((
        Operation {
            path,
            allowance_mm: finish.allowance_mm,
            target_faces: finish.target_faces.clone(),
        },
        elapsed,
    ))
}
