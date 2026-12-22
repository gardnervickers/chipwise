//! The first operation can end at two equivalent physical angles.
//! Only one lets the next operation run without an interruption.
use chipwise_geom::{Curve3, Unit3, Vec3};
use chipwise_kinematics::{
    Kinematics, LowerOptions, LoweredItem, LoweringError, MachineModel, Setup, lower, profiles,
};
use chipwise_toolpath::{
    Feed, InterpRule, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath,
};

fn bounded(limit: f64) -> MachineModel {
    let mut record = profiles::named("xyza-table").unwrap().machine().clone();
    record.rotaries[0].winding_limit_deg = Some(limit);
    MachineModel::from_machine(&record)
        .unwrap()
        .without_bodies()
}

fn pair(kin: &dyn Kinematics, sign: f64) -> [Toolpath; 2] {
    let axis = |angle: f64| {
        Unit3::new(Vec3::from_array(
            kin.forward([0., 0., 0., angle * sign, 0., 0.]).axis,
        ))
        .unwrap()
    };
    let path = |id: &str, span| Toolpath {
        op: OpId(id.into()),
        tool: ToolId("tool".into()),
        spans: vec![span],
        tolerance: Default::default(),
    };
    let feed = Feed::PerMinute(120.);
    let first = path(
        "row",
        Span::ConstantAxis {
            axis: axis(120.),
            moves: vec![Move {
                curve: Curve3::Line {
                    from: Vec3::ZERO,
                    to: Vec3::X,
                },
                kind: MoveKind::Cut,
                feed,
                tag: Default::default(),
            }],
        },
    );
    let next = path(
        "wrap",
        Span::Simultaneous {
            samples: (0..=18)
                .map(|i| PoseSample {
                    tip: Vec3::X * (1. + f64::from(i)),
                    axis: axis(120. + f64::from(i) * 10.),
                    kind: MoveKind::Cut,
                    feed,
                    tag: Default::default(),
                    contact: None,
                })
                .collect(),
            rule: InterpRule::TipLinearAxisSlerp,
        },
    );
    [first, next]
}

#[test]
fn opposite_suffixes_need_opposite_lifts_without_rewinding_the_cut() {
    let machine = bounded(270.);
    let setup = Setup::default();
    for sign in [-1., 1.] {
        let paths = pair(machine.kinematics(&setup).unwrap().as_ref(), sign);
        for allow_rewind in [true, false] {
            let options = LowerOptions {
                allow_rewind,
                ..Default::default()
            };
            let first = lower(&paths[..1], &machine, &setup, &options, None).unwrap();
            assert!((first.moves().last().unwrap().to[3] - sign * 120.).abs() < 1e-8);
            let whole = lower(&paths, &machine, &setup, &options, None).unwrap();
            assert!((whole.moves().next().unwrap().from[3] + sign * 240.).abs() < 1e-8);
            assert!((whole.moves().last().unwrap().to[3] + sign * 60.).abs() < 1e-8);
            assert!(
                whole
                    .items
                    .iter()
                    .all(|item| matches!(item, LoweredItem::Move(_)))
            );
        }
    }
}

#[test]
fn an_exact_index_cannot_be_replaced_by_an_equivalent_turn() {
    let machine = bounded(270.);
    let setup = Setup::default();
    let paths = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let options = LowerOptions {
        allow_rewind: false,
        indexed_rotaries: [("row".into(), [0., 0., 0., 120., 0., 0.])].into(),
        exact_index_windings: true,
        ..Default::default()
    };
    assert!(
        matches!(lower(&paths, &machine, &setup, &options, None), Err(LoweringError::WindingExhausted{at}) if at.op == 1)
    );
}

/// A spherical exclusion about a point on a unit-length shank, measured
/// relative to the tip. For any trial, the displacement bound must fit
/// inside one endpoint's available margin.
struct ForbiddenAxis(Unit3);
impl chipwise_kinematics::PoseClearance for ForbiddenAxis {
    fn pose_margin(&self, _: Vec3, axis: Unit3) -> f64 {
        axis.get().distance(self.0.get()) - 0.1
    }

    fn path_clear(&self, poses: &[(Vec3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        for (i, &bound) in bounds.iter().enumerate() {
            if self.pose_margin(poses[i].0, poses[i].1) <= bound {
                return Err(i);
            }
        }
        Ok(())
    }
}

#[test]
fn a_blocked_short_turn_needs_the_other_signed_route_or_a_refusal() {
    let setup = Setup {
        start_joints: Some([0.; 6]),
        ..Default::default()
    };
    let machine = bounded(270.);
    let kin = machine.kinematics(&setup).unwrap();
    let paths = pair(kin.as_ref(), 1.);
    let obstacle = ForbiddenAxis(
        Unit3::new(Vec3::from_array(
            kin.forward([0., 0., 0., 60., 0., 0.]).axis,
        ))
        .unwrap(),
    );
    let mut options = LowerOptions {
        clearance_radius_mm: 1.,
        allow_rewind: false,
        ..Default::default()
    };
    for indexed in [false, true] {
        if indexed {
            options
                .indexed_rotaries
                .insert("row".into(), [0., 0., 0., 120., 0., 0.]);
        }
        let free = profiles::named("xyza-table").unwrap().without_bodies();
        for tested in [&machine, &free] {
            let lowered = lower(&paths[..1], tested, &setup, &options, Some(&obstacle)).unwrap();
            assert!((lowered.moves().last().unwrap().to[3] + 240.).abs() < 1e-8);
            assert!(lowered.moves().all(|m| m.from[3] >= m.to[3] - 1e-8));
        }
    }
    options.exact_index_windings = true;
    assert!(matches!(
        lower(&paths[..1], &machine, &setup, &options, Some(&obstacle)),
        Err(LoweringError::RepositionBlocked { .. })
    ));
}

#[test]
fn an_edited_successor_does_not_replace_the_cached_preferred_operation() {
    use chipwise_kinematics::lower::{
        Carried, LowerControl, OperationLowering, OperationStore, lower_reusing,
    };
    use std::sync::{Arc, Mutex};

    // The first operation and the setup never change; only memoize it.
    #[derive(Default)]
    struct Prefix(Mutex<Option<(Carried, Arc<OperationLowering>)>>);
    impl OperationStore for Prefix {
        fn load(&self, op: usize, entry: &Carried) -> Option<Arc<OperationLowering>> {
            let store = self.0.lock().unwrap();
            let (original, result) = store.as_ref()?;
            (op == 0 && original == entry).then(|| result.clone())
        }
        fn save(&self, op: usize, entry: &Carried, result: &Arc<OperationLowering>) {
            if op == 0 {
                *self.0.lock().unwrap() = Some((entry.clone(), result.clone()));
            }
        }
    }
    let machine = bounded(270.);
    let setup = Setup::default();
    let mut paths = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let prefix = Prefix::default();
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    for last in [7, 19, 7, 19] {
        let Span::Simultaneous { samples, .. } = &mut paths[1].spans[0] else {
            unreachable!()
        };
        let Span::Simultaneous { samples: all, .. } =
            &pair(machine.kinematics(&setup).unwrap().as_ref(), 1.)[1].spans[0]
        else {
            unreachable!()
        };
        *samples = all[..last].to_vec();
        let warm = lower_reusing(
            &paths,
            &machine,
            &setup,
            &options,
            None,
            &LowerControl::default(),
            Some(&prefix),
        )
        .unwrap();
        let cold = lower(&paths, &machine, &setup, &options, None).unwrap();
        assert_eq!(warm, cold);
        assert_eq!(warm.continuation.changed, last == 19);
        assert_eq!(
            warm.continuation.extra_operations,
            if last == 19 { 2 } else { 0 }
        );
    }
}

#[test]
fn a_long_unresolved_suffix_consumes_the_same_bound_on_each_run() {
    let machine = bounded(270.);
    let setup = Setup::default();
    let [prefix, wrap] = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let mut paths = vec![prefix];
    for i in 0..40 {
        paths.push(Toolpath {
            op: OpId(format!("pause-{i}")),
            tool: wrap.tool.clone(),
            spans: vec![Span::Event(chipwise_toolpath::MachineEvent::Dwell {
                seconds: 0.01,
            })],
            tolerance: Default::default(),
        });
    }
    paths.push(wrap);
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    for _ in 0..2 {
        let err = lower(&paths, &machine, &setup, &options, None).unwrap_err();
        assert!(
            matches!(&err, LoweringError::ContinuationLimit { witness } if matches!(witness.as_ref(), LoweringError::WindingExhausted {at} if at.op == 41)),
            "{err}"
        );
        assert_eq!(err.finding().class, chipwise_finding::Class::Inconclusive);
    }
    let incumbent = lower(&paths, &machine, &setup, &LowerOptions::default(), None).unwrap();
    assert!(incumbent.continuation.limited);
    assert_eq!(incumbent.continuation.extra_operations, 32);
    assert!(!incumbent.continuation.changed);
}

#[test]
fn a_real_start_at_the_same_pose_binds_the_turn_and_a_new_limit_changes_the_route() {
    let narrow = bounded(270.);
    let wide = bounded(360.);
    let paths = pair(narrow.kinematics(&Setup::default()).unwrap().as_ref(), 1.);
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    for (angle, machine, allowed) in [
        (120., &narrow, false),
        (-240., &narrow, true),
        (120., &wide, true),
    ] {
        let setup = Setup {
            start_joints: Some([0., 0., 0., angle, 0., 0.]),
            ..Default::default()
        };
        let mut indexed = options.clone();
        indexed
            .indexed_rotaries
            .insert("row".into(), [0., 0., 0., 120., 0., 0.]);
        for choice in [&options, &indexed] {
            let result = lower(&paths, machine, &setup, choice, None);
            if allowed {
                let lowered = result.unwrap();
                assert_eq!(lowered.continuation.extra_operations, 0);
                assert!((lowered.moves().next().unwrap().from[3] - angle).abs() < 1e-8);
                assert!((lowered.moves().last().unwrap().to[3] - angle - 180.).abs() < 1e-8);
            } else {
                assert!(
                    matches!(result, Err(LoweringError::WindingExhausted { at }) if at.op == 1)
                );
            }
        }
    }
}

#[test]
fn the_same_joint_search_works_at_a_tilted_compound_index() {
    // At A20 C20, the two branches on this machine are C20 and C-160.
    // The remainder turns to C236 and can only continue on the second.
    let machine = profiles::named("xyzac-tight").unwrap().without_bodies();
    let setup = Setup::default();
    let kin = machine.kinematics(&setup).unwrap();
    let axis =
        |c| Unit3::new(Vec3::from_array(kin.forward([0., 0., 0., 20., 0., c]).axis)).unwrap();
    let mut paths = pair(kin.as_ref(), 1.);
    let Span::ConstantAxis { axis: first, .. } = &mut paths[0].spans[0] else {
        unreachable!()
    };
    *first = axis(20.);
    let Span::Simultaneous { samples, .. } = &mut paths[1].spans[0] else {
        unreachable!()
    };
    for (i, sample) in samples.iter_mut().enumerate() {
        sample.axis = axis(20. + i as f64 * 12.);
    }
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let solved = lower(&paths, &machine, &setup, &options, None).unwrap();
    assert!(solved.continuation.changed);
    assert!(solved.moves().all(|m| m.from[3] < 0. && m.to[3] < 0.));
    assert!((solved.moves().last().unwrap().to[5] - 56.).abs() < 1e-8);
}

#[test]
fn a_declared_turn_can_change_lift_but_never_an_uninterrupted_span() {
    use chipwise_toolpath::{Clearance, RepositionReason};
    let machine = bounded(270.);
    let setup = Setup {
        start_joints: Some([0., 0., 0., 120., 0., 0.]),
        ..Default::default()
    };
    let [mut row, wrap] = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let joint = row.end_pose().unwrap();
    row.spans.extend(wrap.spans);
    assert!(matches!(
        lower(std::slice::from_ref(&row), &machine, &setup, &options, None),
        Err(LoweringError::WindingExhausted { .. })
    ));
    row.spans.insert(
        1,
        Span::Reposition {
            from: joint,
            to: joint,
            via: Clearance::Plane {
                point: joint.tip + 10. * joint.axis.get(),
                normal: joint.axis,
            },
            reason: RepositionReason::BetweenPasses,
        },
    );
    let approved = lower(&[row], &machine, &setup, &options, None).unwrap();
    let turns: Vec<_> = approved
        .items
        .iter()
        .filter_map(|item| match item {
            LoweredItem::Reposition(turn) => Some(turn),
            _ => None,
        })
        .collect();
    assert_eq!(turns.len(), 1);
    let turn = &turns[0].expanded;
    assert!((turn.first().unwrap().from[3] - 120.).abs() < 1e-8);
    assert!((turn.last().unwrap().to[3] + 240.).abs() < 1e-8);
    assert!(turn.iter().all(|m| m.source.span == 1));
    assert!(
        approved
            .moves()
            .filter(|m| m.semantic == MoveKind::Cut)
            .all(|m| matches!(m.source.span, 0 | 2))
    );
}

#[test]
fn cancel_during_suffix_retry_never_publishes_the_interrupted_incumbent() {
    use chipwise_kinematics::{LowerControl, LowerStage, lower_with_control};
    use std::sync::atomic::{AtomicBool, Ordering};
    let machine = bounded(270.);
    let setup = Setup::default();
    let paths = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let seen = AtomicBool::new(false);
    let cancel = AtomicBool::new(false);
    let progress = |op, stage, fraction| {
        if op == 0
            && stage == LowerStage::Select
            && fraction == 0.
            && seen.swap(true, Ordering::Relaxed)
        {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let result = lower_with_control(
        &paths,
        &machine,
        &setup,
        &Default::default(),
        None,
        &LowerControl {
            cancel: Some(&cancel),
            progress: Some(&progress),
        },
    );
    assert!(matches!(result, Err(LoweringError::Canceled)));
}

#[test]
fn reordered_wrap_sets_its_own_winding_before_the_row() {
    let machine = bounded(270.);
    let setup = Setup::default();
    let [row, wrap] = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let ordered = lower(&[wrap, row], &machine, &setup, &options, None).unwrap();
    assert!(!ordered.continuation.changed);
    let first = ordered.moves().next().unwrap();
    assert_eq!(ordered.ops[first.op].0, "wrap");
    assert!((first.from[3] + 240.).abs() < 1e-8);
    let last = ordered.moves().last().unwrap();
    assert_eq!(ordered.ops[last.op].0, "row");
    assert_eq!(last.from[3], last.to[3]);
}

#[test]
fn lifting_an_automatic_index_spares_a_legal_but_costly_interruption() {
    let machine = bounded(270.);
    let setup = Setup::default();
    let paths = pair(machine.kinematics(&setup).unwrap().as_ref(), 1.);
    let mut options = LowerOptions {
        allow_rewind: true,
        indexed_rotaries: [("row".into(), [0., 0., 0., 120., 0., 0.])].into(),
        exact_index_windings: true,
        ..Default::default()
    };
    let pinned = lower(&paths, &machine, &setup, &options, None).unwrap();
    options.exact_index_windings = false;
    let free = lower(&paths, &machine, &setup, &options, None).unwrap();
    let turns = |path: &chipwise_kinematics::Lowered| {
        path.items
            .iter()
            .filter(|i| matches!(i, LoweredItem::Reposition(_)))
            .count()
    };
    assert_eq!((turns(&pinned), turns(&free)), (1, 0));
    assert_eq!(pinned.moves().next().unwrap().from[3], 120.);
    assert_eq!(free.moves().next().unwrap().from[3], -240.);
    assert!(free.continuation.changed);
    assert!(free.total_time_s < pinned.total_time_s);
    eprintln!(
        "exact-stop seconds: pinned {}, automatic {}",
        pinned.total_time_s, free.total_time_s
    );
}
