use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::stock::{
    StockShape,
    proof::{Bounds, Class},
    seed,
};
use chipwise_kinematics::{Setup, Xyz, profiles};

fn blank(min: [f64; 3], max: [f64; 3]) -> Prefix {
    seed::shape(StockShape::Box { min, max }).unwrap()
}

fn mill() -> Tool {
    Tool::from_shape(
        1,
        CutterShape::Flat { diameter: 1. },
        2.,
        3.,
        1.,
        &[(4., 1.)],
    )
    .unwrap()
}

fn travel(from: [f64; 3], to: [f64; 3]) -> JointMove {
    let xyz = |[x, y, z]: [f64; 3]| [x, y, z, 0., 0., 0.];
    let mut m = JointMove::new(MoveKind::Rapid, xyz(from), xyz(to), 0., 1.);
    m.tool = Some(0);
    m
}

fn check(seed: Prefix, moves: &[JointMove]) -> StockAudit {
    verify_stock_motion(
        seed,
        &Xyz::default(),
        moves,
        &[mill()],
        &AtomicBool::new(false),
    )
    .unwrap()
}

#[test]
fn the_first_pose_cannot_be_excused_by_a_later_cut() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let start = [0., 0., -0.25];
    let mut plunge = travel([0., 0., 1.], start);
    plunge.kind = MoveKind::Linear;
    let retract = travel(start, [0., 0., 1.]);
    let first = check(seed.clone(), &[retract, plunge]);
    assert_eq!(first.contacts, 1, "{first:?}");
    assert_eq!(first.issues[0].index, 0);
    let legal = check(seed.clone(), &[plunge, retract]);
    assert!(legal.is_clear(), "{legal:?}");
    assert_eq!(legal.retraces, 1);
    let shifted = check(seed, &[plunge, travel([0.1, 0., -0.25], [0.1, 0., 1.])]);
    assert!(!shifted.is_clear());
}

#[test]
fn withdrawal_matches_the_tool_and_active_gauge() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let bottom = [0., 0., -0.25];
    let mut plunge = travel([0., 0., 1.], bottom);
    plunge.kind = MoveKind::Linear;
    let mut up = travel(bottom, [0., 0., 1.]);
    up.kind = MoveKind::Linear;
    up.semantic = Some(chipwise_sim::motion::MoveSemantic::Retract);
    let mut other = mill();
    other.number += 1;
    let test = |m| {
        verify_stock_motion(
            seed.clone(),
            &Xyz::default(),
            &[plunge, m],
            &[mill(), other.clone()],
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    assert_eq!(test(up).retraces, 1);
    up.tool = Some(1);
    let swapped = test(up);
    assert!(!swapped.is_clear() && swapped.retraces == 0, "{swapped:?}");
    up.tool = Some(0);
    up.gauge_length += 1.;
    let shifted = test(up);
    assert!(!shifted.is_clear() && shifted.retraces == 0, "{shifted:?}");
}

#[test]
fn a_feed_link_cannot_cut_and_an_unmodeled_joint_cannot_clear() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let mut m = travel([-2., 0., -0.25], [2., 0., -0.25]);
    m.kind = MoveKind::Linear;
    m.semantic = Some(chipwise_sim::motion::MoveSemantic::Link);
    m.op = Some(0);
    m.line = 22;
    m.source = Some(chipwise_sim::motion::MoveSource { span: 1, index: 9 });
    let audit = check(seed.clone(), &[m]);
    assert_eq!(audit.contacts, 1, "{audit:?}");
    let point = audit.issues[0].progress.unwrap();
    assert!(point > 0. && point < 1.);
    let ctx = Context {
        setup: Some("top"),
        ops: &["op".into()],
        tolerance: 0.01,
        mesh_deflection: 0.,
        excess: false,
    };
    let mut findings = vec![];
    audit.extend_findings(&[m], &ctx, &mut findings);
    let finding = &findings[0];
    assert_eq!(finding.code, code::NONCUTTING_FEED_INTO_STOCK);
    assert_eq!(finding.t, Some(m.time_at(point)));
    assert_eq!(finding.line, Some(22));
    assert_eq!(finding.source, span(m.source));
    assert_eq!(finding.op.as_deref(), Some("op"));
    assert!(finding.blocks_post() && finding.dangerous());
    assert_eq!(
        StockOutcome::Contact(finding.at.unwrap().xyz),
        audit.issues[0].outcome
    );
    m.to[3] = 360.;
    assert_eq!(check(seed, &[m]).stopped, Some(Reason::Unsupported));
}

#[test]
fn a_stop_during_indexing_leaves_the_input_intact_for_retry() {
    let seed = blank([-2., -2., -1.], [2., 2., 0.]);
    let mut m = travel([1., 0., -0.5], [1., 0., -0.5]);
    m.kind = MoveKind::Arc {
        center: [0., 0., -0.5],
        normal: [0., 0., 1.],
        sweep: std::f64::consts::TAU,
    };
    let count = std::cell::Cell::new(0);
    let stop = || {
        count.set(count.get() + 1);
        count.get() == 48
    };
    let run = |incoming, cancel: &dyn Fn() -> bool| {
        let mut budget = Budget::new(1 << 20, 1 << 20, cancel);
        append_motion(
            incoming,
            &Xyz::default(),
            &[m],
            &[mill()],
            1.,
            0.002,
            &mut budget,
        )
    };
    assert!(matches!(run(seed.clone(), &stop), Err(Stop::Canceled)));
    let after = run(seed, &stop).unwrap().fingerprint().unwrap();
    let fresh = run(blank([-2., -2., -1.], [2., 2., 0.]), &|| false)
        .unwrap()
        .fingerprint()
        .unwrap();
    assert_eq!(after, fresh);
}

#[test]
fn a_holder_can_crash_during_a_cut() {
    let mut cut = travel([-4., 0., 0.], [4., 0., 0.]);
    cut.kind = MoveKind::Linear;
    let hit = check(blank([-0.1, 1.0, 3.3], [0.1, 1.5, 3.7]), &[cut]);
    assert_eq!(hit.contacts, 1, "{hit:?}");
    assert_eq!(hit.issues[0].component, Some(Component::Holder));
    let clear = check(blank([-0.1, 2.1, 3.3], [0.1, 2.5, 3.7]), &[cut]);
    assert!(clear.is_clear(), "{clear:?}");
}

#[test]
fn a_rounding_change_crosses_the_blank_surface() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.0004]);
    let crossing = |z| travel([-2., 0., z], [2., 0., z]);
    let planned = check(seed.clone(), &[crossing(0.00049)]);
    assert!(planned.is_clear(), "{planned:?}");
    let mut config = chipwise_gcode::contract::MachineConfig {
        initial_machine_xyz: [-2., 0., 2.],
        initial_tool: Some(1),
        ..Default::default()
    };
    config.work_offsets.insert("G54".into(), [0.; 3]);
    let run = |digits| {
        let source = format!(
            "G21 G90 G54 G17 G61.1\nG0 Z{:.digits$}\nG0 X2\nM30\n",
            0.00049
        );
        let read = chipwise_sim::motion::decode_with_tools(
            &source,
            &config,
            &Xyz::default(),
            &[],
            None,
            &Default::default(),
        );
        assert_eq!(read.moves.len(), 2, "{:?}", read.findings);
        assert_eq!(read.moves[1].line, 3);
        check(seed.clone(), &read.moves)
    };
    assert!(run(5).is_clear());
    let posted = run(3);
    assert_eq!(posted.contacts, 1, "{posted:?}");
    assert_eq!(posted.issues[0].index, 1);
}

#[test]
fn entering_a_move_includes_its_pose_and_cancellation_returns_no_evidence() {
    let seed = blank([-2., -2., -1.], [2., 2., 0.]);
    let mut m = travel([0., 0., -0.5], [1.5, 0., -0.5]);
    m.kind = MoveKind::Linear;
    let tools = [mill()];
    let query = |end| {
        let mut budget = Budget::new(100000, 1 << 20, &|| false);
        let result = append_motion(
            seed.clone(),
            &Xyz::default(),
            &[m],
            &tools,
            end,
            0.002,
            &mut budget,
        )
        .unwrap();
        let p = [0., 0., -0.25];
        result
            .classify(Bounds { min: p, max: p }, &mut budget)
            .unwrap()
    };
    assert_eq!(query(0.), Class::Air);
    let canceled = AtomicBool::new(true);
    assert!(matches!(
        verify_stock_motion(seed.clone(), &Xyz::default(), &[m], &tools, &canceled),
        Err(Stop::Canceled)
    ));
    canceled.store(false, Ordering::Relaxed);
    assert!(
        verify_stock_motion(seed, &Xyz::default(), &[m], &tools, &canceled)
            .unwrap()
            .is_clear()
    );
}

#[test]
fn joint_rotation_passes_through_a_dangerous_midpoint() {
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = model.kinematics(&Setup::default()).unwrap();
    let mut turn = travel([0., 0., 50.], [0., 0., 50.]);
    turn.to[3] = 180.;
    let p = turn.pose(machine.as_ref(), 0.5);
    let target: [f64; 3] = std::array::from_fn(|i| p.tip[i] + 0.8 * p.axis[i]);
    let seed = blank(target.map(|x| x - 0.2), target.map(|x| x + 0.2));
    let audit = |m| {
        verify_stock_motion(
            seed.clone(),
            machine.as_ref(),
            &[m],
            &[mill()],
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    for joints in [turn.from, turn.to] {
        let mut at = turn;
        at.from = joints;
        at.to = joints;
        let endpoint = audit(at);
        assert!(endpoint.is_clear(), "{endpoint:?}");
    }
    let mid = audit(turn);
    assert_eq!(mid.contacts, 1, "{mid:?}");
}

#[test]
fn a_quarter_arc_respects_the_sense_before_the_endpoint() {
    let seed = blank([-2., -2., -1.], [2., 2., 0.]);
    let tools = [mill()];
    let point = Bounds::point([0., 1., -0.25]);
    let inspect = |turns: f64, fraction| {
        let mut m = travel([1., 0., -0.5], [1., 0., -0.5]);
        m.kind = MoveKind::Arc {
            center: [0., 0., -0.5],
            normal: [0., 0., 1.],
            sweep: turns * std::f64::consts::TAU,
        };
        let mut budget = Budget::new(1 << 20, 1 << 20, &|| false);
        let prefix = append_motion(
            seed.clone(),
            &Xyz::default(),
            &[m],
            &tools,
            fraction,
            0.002,
            &mut budget,
        )
        .unwrap();
        prefix.classify(point, &mut budget).unwrap()
    };
    assert_eq!(inspect(1., 0.), Class::Solid);
    assert_eq!(inspect(1., 0.25), Class::Air);
    assert_eq!(inspect(-1., 0.25), Class::Solid);
    assert_eq!(inspect(-1., 1.), Class::Air);
}

#[test]
fn pressure_history_and_invalid_progress_cannot_certify_an_empty_sweep() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let mut m = travel([-2., 0., 2.], [2., 0., 2.]);
    let tools = [mill()];
    let mut small = Budget::new(32, 0, &|| false);
    assert!(matches!(
        append_motion(
            seed.clone(),
            &Xyz::default(),
            &[m],
            &tools,
            1.,
            0.002,
            &mut small
        ),
        Err(Stop::Unknown(Reason::Memory))
    ));
    assert!(matches!(
        append_motion(
            seed.clone(),
            &Xyz::default(),
            &[m],
            &tools,
            f64::NAN,
            0.002,
            &mut small
        ),
        Err(Stop::Invalid)
    ));
    let clear = check(seed.clone(), &[m]);
    assert!(clear.is_clear(), "{clear:?}");
    m.tool = None;
    let unknown = check(seed, &[m]);
    assert!(!unknown.is_clear());
    assert_eq!(unknown.stopped, Some(Reason::History));
    let mut findings = Vec::new();
    let ctx = super::super::Context {
        setup: Some("side"),
        ops: &[],
        tolerance: 0.05,
        mesh_deflection: 0.,
        excess: false,
    };
    unknown.extend_findings(&[m], &ctx, &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].code, code::STOCK_UNCERTAIN);
    assert!(!findings[0].blocks_post());
}

#[test]
fn grouped_stock_uncertainty_keeps_disjoint_runs_and_the_first_exemplar() {
    let mut moves = vec![travel([0.; 3], [1.; 3]); 7];
    for m in &mut moves {
        m.op = Some(0);
    }
    moves[1].line = 23;
    moves[1].source = Some(chipwise_sim::motion::MoveSource { span: 3, index: 7 });
    moves[6].op = Some(1);
    let mut audit = StockAudit::default();
    let unknown = |index, reason| StockIssue {
        index,
        span: [0.25, 0.5],
        progress: None,
        component: Some(Component::Shank),
        outcome: StockOutcome::Unknown(reason),
    };
    audit.record(unknown(1, Reason::Boundary));
    audit.record(unknown(2, Reason::Boundary));
    audit.record(StockIssue {
        outcome: StockOutcome::Contact([0.5, 0., 0.]),
        progress: Some(0.4),
        ..unknown(3, Reason::Boundary)
    });
    audit.record(unknown(5, Reason::Work));
    audit.record(unknown(6, Reason::Boundary));
    let mut findings = vec![];
    let context = Context {
        setup: Some("top"),
        ops: &["pocket".into(), "face".into()],
        tolerance: 0.01,
        mesh_deflection: 0.,
        excess: false,
    };
    audit.extend_findings(&moves, &context, &mut findings);
    let [group, contact, single] = findings.as_slice() else {
        panic!("{findings:?}");
    };
    assert_eq!(
        group.text(),
        "3 moves with recorded unresolved shank clearance across 2 separate runs. First is move 2 (possible boundary contact). Other moves have different causes"
    );
    assert_eq!(group.op.as_deref(), Some("pocket"));
    assert_eq!(group.tool_part, Some(tool_part(Component::Shank)));
    assert_eq!(group.source, span(moves[1].source));
    assert_eq!(group.line, Some(23));
    assert_eq!(group.t, Some(moves[1].time_at(0.25)));
    assert!(!group.blocks_post());
    assert!(contact.blocks_post());
    assert_eq!(contact.code, code::TOOL_CONTACT);
    assert_eq!(single.op.as_deref(), Some("face"));
    assert_eq!(
        single.text(),
        "Continuous stock clearance unresolved on move 7 (possible boundary contact)"
    );
}

#[test]
fn capped_stock_uncertainty_accounts_for_moves_without_exemplars() {
    let moves = vec![travel([0.; 3], [1.; 3]); MAX_ISSUES + 7];
    let mut audit = StockAudit::default();
    for index in 0..MAX_ISSUES {
        audit.record(StockIssue {
            index,
            span: [0., 1.],
            progress: None,
            component: None,
            outcome: StockOutcome::Unknown(Reason::Precision),
        });
    }
    audit.checked = MAX_ISSUES;
    audit.stop(moves.len(), Reason::Work);
    let context = Context {
        setup: Some("top"),
        ops: &[],
        tolerance: 0.01,
        mesh_deflection: 0.,
        excess: false,
    };
    let mut findings = vec![];
    audit.extend_findings(&moves, &context, &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].text(),
        "255 moves with recorded unresolved clearance. First is move 1 (insufficient input precision). 8 other unresolved moves in this setup have no individual detail"
    );
}

#[test]
fn only_an_uncompensated_feed_link_may_land_between_two_prior_swaths() {
    use chipwise_sim::motion::{Feed, MoveSemantic};
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let cut = |y| {
        let mut m = travel([-2., y, -0.25], [2., y, -0.25]);
        m.kind = MoveKind::Linear;
        m
    };
    let mut link = travel([0., 0., 1.], [0., 0., -0.25]);
    let test = |m| check(seed.clone(), &[cut(-0.2), cut(0.2), m]);
    assert!(!test(link).is_clear(), "a rapid cannot invoke landing");
    link.kind = MoveKind::Linear;
    link.semantic = Some(MoveSemantic::Link);
    link.feed = Some(Feed::PerMin(100.));
    let accepted = test(link);
    assert!(accepted.is_clear(), "{accepted:?}");
    assert_eq!(accepted.retraces, 0);
    assert_eq!(accepted.landings, 1);
    link.controller_compensated = true;
    assert!(!test(link).is_clear());
    link.controller_compensated = false;
    link.to[2] -= 0.0001;
    assert!(!test(link).is_clear());
}

#[test]
fn zero_wear_still_marks_the_entry_cuts_and_exit_on_decoding() {
    use chipwise_gcode::{
        contract::{MachineConfig, Tool as ControllerTool},
        linuxcnc::wear_guard_blocks,
    };
    let guard = wear_guard_blocks(7, 4, false, 0.2).join("\n");
    let source = format!(
        "T7 M6\nG21 G17 G90 G40\nG0 Y-1\n{guard}\nG41 D7 G1 Y0 F100\nG1 X2\nG3 X3 Y1 I0 J1\nG2 X4 Y2 I1 J0\nG1 X6\nG40 G1 X7\nG0 Y4\nM2\n"
    );
    let config = MachineConfig {
        tools: [(
            7,
            ControllerTool {
                length_mm: 20.,
                diameter_mm: 8.,
            },
        )]
        .into(),
        ..Default::default()
    };
    let result = chipwise_sim::motion::decode_with_tools(
        &source,
        &config,
        &Xyz::default(),
        &[],
        None,
        &Default::default(),
    );
    assert_eq!(
        result
            .moves
            .iter()
            .map(|m| m.controller_compensated)
            .collect::<Vec<_>>(),
        [false, true, true, true, true, true, true, false],
        "{:?}",
        result.findings
    );
}

#[test]
fn level_feed_needs_the_complete_strip_and_both_caps() {
    let seed = blank([-2., -2., -1.], [2., 2., 0.]);
    let cut = |y| {
        let mut m = travel([-2., y, -0.25], [2., y, -0.25]);
        m.kind = MoveKind::Linear;
        m
    };
    let mut feed = travel([-0.5, 0., -0.25], [0.5, 0., -0.25]);
    let test = |m| check(seed.clone(), &[cut(-0.2), cut(0.2), m]);
    assert!(!test(feed).is_clear());
    feed.kind = MoveKind::Linear;
    feed.semantic = Some(MoveSemantic::Link);
    feed.feed = Some(Feed::PerMin(100.));
    let on_floor = test(feed);
    assert!(on_floor.is_clear(), "{on_floor:?}");
    assert_eq!(on_floor.level_feeds, 1);
    let open_edge = check(seed.clone(), &[cut(-0.2), feed]);
    assert!(!open_edge.is_clear());
    feed.to[1] += 0.3;
    assert!(!test(feed).is_clear());
}

#[test]
fn rapid_down_needs_peck_intent_even_in_a_perfect_hole() {
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let mut down = travel([0., 0., 1.], [0., 0., -0.3]);
    let up = travel([0., 0., -0.3], [0., 0., 1.]);
    let mut cut = down;
    cut.kind = MoveKind::Linear;
    let test = |m| check(seed.clone(), &[cut, up, m]);
    let unmarked = test(down);
    assert!(!unmarked.is_clear(), "{unmarked:?}");
    down.chip_clearance = true;
    let peck = test(down);
    assert!(peck.is_clear(), "{peck:?}");
    assert_eq!(peck.retraces, 2);
    down.to[2] -= 0.05;
    assert!(!test(down).is_clear());
}

#[test]
fn the_exact_closed_endpoint_of_an_arc_supports_an_axial_withdrawal() {
    let seed = blank([-2., -2., -1.], [2., 2., 0.]);
    let mut arc = travel([1., 0., -0.25], [0., 1., -0.25]);
    arc.kind = MoveKind::Arc {
        center: [0., 0., -0.25],
        normal: [0., 0., 1.],
        sweep: std::f64::consts::FRAC_PI_2,
    };
    let up = travel([0., 1., -0.25], [0., 1., 1.]);
    let result = check(seed, &[arc, up]);
    assert!(result.is_clear(), "{result:?}");
    assert_eq!(result.retraces, 1);
}

#[test]
fn a_decoded_peck_can_return_to_the_previous_bore() {
    let mut config = chipwise_gcode::contract::MachineConfig {
        initial_machine_xyz: [0., 0., 1.],
        initial_tool: Some(1),
        ..Default::default()
    };
    config.work_offsets.insert("G54".into(), [0.; 3]);
    let mut read = chipwise_sim::motion::decode_with_tools(
        "G21 G90 G94 G17 G54 G61.1\nG99 G83 X0 Y0 Z-0.875 R0.125 Q0.5 F100\nG80\nM30\n",
        &config,
        &Xyz::default(),
        &[],
        None,
        &Default::default(),
    );
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let actual = check(seed.clone(), &read.moves);
    assert!(actual.is_clear(), "{actual:?} {:?}", read.findings);
    let down = read
        .moves
        .iter_mut()
        .find(|m| m.kind == MoveKind::Rapid && m.to[2] < 0. && m.from[2] > 0.)
        .expect("G83 re-entry");
    assert!(down.chip_clearance);
    down.chip_clearance = false;
    assert!(!check(seed, &read.moves).is_clear());
}

#[test]
fn repeated_queries_share_the_move_and_job_limits() {
    let mut audit = Budget::new(AUDIT_WORK, AUDIT_BYTES, &|| false);
    let mut movement = Outcome::default();
    let limit = MOVE_WORK / 32;
    for _ in 0..32 {
        movement
            .query(&mut audit, &|| false, limit, |q| {
                q.reserve(11)?;
                q.charge(limit)
            })
            .unwrap();
    }
    assert_eq!(audit.stats().work, MOVE_WORK);
    assert_eq!(audit.stats().peak_bytes, 11);
    assert_eq!(audit.stats().bytes, 0);
    let one = |q: &mut Budget<'_>| q.charge(1);
    assert_eq!(
        movement.query(&mut audit, &|| false, limit, one),
        Err(Stop::Unknown(Reason::Work))
    );
    let mut next = Outcome::default();
    next.query(&mut audit, &|| false, limit, one).unwrap();
    audit.charge(AUDIT_WORK - audit.stats().work - 1).unwrap();
    assert_eq!(
        next.query(&mut audit, &|| false, limit, |q| q.charge(2)),
        Err(Stop::Unknown(Reason::Work))
    );
    next.query(&mut audit, &|| false, limit, one).unwrap();
    assert_eq!(audit.stats().work, AUDIT_WORK);
    assert_eq!(
        next.query(&mut audit, &|| false, limit, one),
        Err(Stop::Unknown(Reason::Work))
    );
}

#[test]
fn oblique_departure_needs_explicit_linear_retract_and_prior_matching_cut() {
    let seed = blank([-1., -1., -1.], [0., 1., 0.]);
    let end = [0.25, 0., -0.25];
    let mut cut = travel([-2., 0., -0.25], end);
    cut.kind = MoveKind::Linear;
    let mut retract = travel(end, [0.65, 0., 1.]);
    retract.kind = MoveKind::Linear;
    retract.semantic = Some(MoveSemantic::Retract);
    retract.feed = Some(Feed::PerMin(125.));
    let test = |exit| check(seed.clone(), &[cut, exit]);
    let covered = test(retract);
    assert!(covered.is_clear(), "{covered:?}");
    assert_eq!(covered.withdrawals, 1);
    assert_eq!(check(seed.clone(), &[retract]).contacts, 1);
    for change in [
        (|m: &mut JointMove| m.kind = MoveKind::Rapid) as fn(&mut JointMove),
        |m| m.semantic = Some(MoveSemantic::Link),
        |m| m.feed = None,
        |m| m.controller_compensated = true,
        |m| m.gauge_length += 1.,
        |m| m.from[2] -= 0.001,
    ] {
        let mut changed = retract;
        change(&mut changed);
        let audit = test(changed);
        assert!(!audit.is_clear(), "{changed:?} {audit:?}");
        assert_eq!(audit.withdrawals, 0);
    }
}

#[test]
fn straight_travel_over_dense_swaths_can_spend_the_remaining_move_budget() {
    // Flat cutters leave a corridor of width 1.5, with 0.25 side
    // clearance on the query and 0.35 to its floor. Multiple lateral
    // swaths are necessary even when the tool stays on the centerline.
    let seed = blank([-3., -2., -1.], [3., 2., 0.]);
    let cuts: Vec<_> = (0..4096)
        .map(|i| {
            let y = if i % 2 == 0 { 0.25 } else { -0.25 };
            let x = 1.5 + 0.25 * (i as f64 / 4096.);
            let mut cut = travel([-x, y, -0.6], [x, y, -0.6]);
            cut.kind = MoveKind::Linear;
            cut
        })
        .collect();
    let mut budget = Budget::new(AUDIT_WORK, AUDIT_BYTES, &|| false);
    let incoming = append_motion(
        seed,
        &Xyz::default(),
        &cuts,
        &[mill()],
        1.,
        0.02,
        &mut budget,
    )
    .unwrap();
    let down = travel([0., 0., 1.], [0., 0., -0.25]);
    let clear = check(incoming.clone(), &[down]);
    assert!(clear.is_clear(), "{clear:?}");
    assert!(clear.stats.work < MOVE_WORK, "{clear:?}");
    let shifted = travel([0., 0.5, 1.], [0., 0.5, -0.25]);
    let refusal = check(incoming, &[shifted]);
    assert!(!refusal.is_clear(), "{refusal:?}");
}

#[test]
fn tilted_lift_needs_the_commanded_station_not_a_nearly_axial_chord() {
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = model.kinematics(&Setup::default()).unwrap();
    let frame = machine.as_ref();
    let mut cut = travel([-2., 2.375, 3.125], [1.125, 2.375, 3.125]);
    cut.kind = MoveKind::Linear;
    cut.from[3] = 32.;
    cut.to[3] = 32.;
    let mut up = cut;
    up.from = cut.to;
    up.to[2] = 5.75;
    up.semantic = Some(MoveSemantic::Retract);
    up.feed = Some(Feed::PerMin(140.));
    let from = up.pose(frame, 0.);
    let chord = Stroke {
        profile: Profile::new(&mill()).unwrap(),
        from,
        end: up.pose(frame, 1.).tip,
        cutting: false,
        error: 0.,
    };
    assert!(!chord.axial_withdrawal(false));
    assert_eq!(up.axial_machine_rise(frame), Some(2.625));
    let seed = blank(from.tip.map(|x| x - 0.8), from.tip.map(|x| x + 0.8));
    let run = |moves: &[JointMove]| {
        verify_stock_motion(
            seed.clone(),
            frame,
            moves,
            &[mill()],
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    let audit = run(&[cut, up]);
    assert!(audit.is_clear() && audit.retraces == 1, "{audit:?}");
    assert!(!run(&[up]).is_clear());
    let mut changed = up;
    changed.to[0] = changed.from[0].next_up();
    assert_eq!(changed.axial_machine_rise(frame), None);
    let shifted = run(&[cut, changed]);
    assert!(!shifted.is_clear(), "{shifted:?}");
    let mut drift = up;
    drift.to[1] += 0.01;
    assert_eq!(drift.axial_machine_rise(frame), None);
    let mut tcp = up;
    tcp.interp = chipwise_sim::motion::Interpolation::Tcp;
    assert_eq!(tcp.axial_machine_rise(frame), None);
    let mut orient = up;
    orient.to[3] = orient.to[3].next_up();
    assert_eq!(orient.axial_machine_rise(frame), None);
    let model = profiles::named("xyzbc-head-table").unwrap();
    let head = model.kinematics(&Setup::default()).unwrap();
    let mut vertical = up;
    vertical.from[3] = 0.;
    vertical.to[3] = 0.;
    assert_eq!(vertical.axial_machine_rise(head.as_ref()), None);
    let mut rapid = up;
    rapid.kind = MoveKind::Rapid;
    assert_eq!(rapid.axial_machine_rise(frame), None);
    let mut compensated = up;
    compensated.controller_compensated = true;
    assert!(!run(&[cut, compensated]).is_clear());
}

#[test]
fn a_tilted_drill_can_reverse_the_same_rounded_plunge_only() {
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = model.kinematics(&Setup::default()).unwrap();
    let frame = machine.as_ref();
    let bottom = [0.012, -0.05, -0.57, -22., 0., 0.];
    let mut r = bottom;
    for (p, n) in r.iter_mut().zip(frame.forward(bottom).axis) {
        *p = ((*p + n * 1.69) * 1000.).round() / 1000.;
    }
    let mut cut = JointMove::new_tcp(MoveKind::Linear, r, bottom, 0., 1.);
    cut.semantic = Some(MoveSemantic::Plunge);
    cut.feed = Some(Feed::PerMin(120.));
    cut.tool = Some(0);
    let mut back = JointMove::new_tcp(MoveKind::Rapid, bottom, r, 1., 2.);
    back.semantic = Some(MoveSemantic::Retract);
    back.tool = Some(0);
    let seed = blank([-1., -1., -1.], [1., 1., 0.]);
    let mut other = mill();
    other.number = 2;
    let run = |m| {
        verify_stock_motion(
            seed.clone(),
            frame,
            &[cut, m],
            &[mill(), other.clone()],
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    let unmarked = run(back);
    assert!(!unmarked.is_clear(), "{unmarked:?}");
    back.chip_clearance = true;
    let clear = run(back);
    assert!(clear.is_clear() && clear.retraces == 1, "{clear:?}");
    let mut changed = back;
    changed.op = Some(1);
    assert!(!run(changed).is_clear());
    let mut changed = back;
    changed.semantic = Some(MoveSemantic::Rapid);
    assert!(!run(changed).is_clear());
    let mut changed = back;
    changed.to[0] = changed.to[0].next_up();
    assert!(!run(changed).is_clear());
    changed.to[0] += 0.1;
    let collision = run(changed);
    assert_eq!(collision.contacts, 1, "{collision:?}");
    let mut changed = back;
    changed.tool = Some(1);
    assert!(!run(changed).is_clear());
    let mut changed = back;
    changed.controller_compensated = true;
    assert!(!run(changed).is_clear());
}

/// Capture of the original tilted drill. The rapid went straight past
/// the feed station to the return plane. The rounded words put fresh
/// material inside the cutter halfway up, despite a clean readback.
#[test]
fn a_decoded_tilted_drill_cannot_skip_the_feed_station() {
    use chipwise_gcode::contract::{MachineConfig, Tool as ControllerTool};
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = model.kinematics(&Setup::default()).unwrap();
    let tool = Tool::from_shape(
        17,
        CutterShape::Drill {
            diameter: 5.,
            point_angle: 118f64.to_radians(),
        },
        32.,
        40.,
        5.,
        &[(16., 35.)],
    )
    .unwrap();
    let mut config = MachineConfig {
        initial_tool: Some(17),
        initial_machine_xyz: [22., -13.9585, 149.6058],
        tools: [(
            17,
            ControllerTool {
                length_mm: 75.,
                diameter_mm: 5.,
            },
        )]
        .into(),
        work_offsets: [("G54".into(), [0.; 3])].into(),
        ..Default::default()
    };
    chipwise_sim::playback::configure_controller(
        &mut config,
        model.machine(),
        [0., 0., 0., -30., 0., 0.],
    )
    .unwrap();
    let run = |via: &str| {
        let text = format!(
            "G21 G90 G94 G17 G54 G61.1\nG43.4 H17\nS3000 M3\n\
                    G0 X22 Y2.067 Z3.5028\nG0 X22 Y2.9832 Z1.916\n\
                    G1 X22 Y12.385 Z-14.3685 G94 F150\n{via}G0 X22 Y2.067 Z3.5028\nM2\n"
        );
        let mut read = chipwise_sim::motion::decode_with_tools(
            &text,
            &config,
            machine.as_ref(),
            &[],
            None,
            &[(17, 75.)].into(),
        );
        assert!(read.findings.is_empty(), "{:?}", read.findings);
        let plunge = read.moves.iter_mut().find(|m| m.line == 6).unwrap();
        plunge.semantic = Some(MoveSemantic::Plunge);
        let lift = read.moves.iter_mut().find(|m| m.line == 7).unwrap();
        lift.semantic = Some(MoveSemantic::Retract);
        lift.chip_clearance = true;
        assert_eq!(lift.from[..3], [22., 12.385, -14.3685]);
        verify_stock_motion(
            blank([0., 0., -14.], [44., 34., 0.]),
            machine.as_ref(),
            &read.moves,
            std::slice::from_ref(&tool),
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    let shortcut = run("");
    assert_eq!(shortcut.contacts, 1, "{shortcut:?}");
    assert_eq!(shortcut.issues[0].component, Some(Component::Cutter));
    let retraced = run("G0 X22 Y2.9832 Z1.916\n");
    assert!(
        retraced.is_clear() && retraced.retraces == 1,
        "{retraced:?}"
    );
}
