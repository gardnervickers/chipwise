//! Only a checked canonical prefix, in order and in its original setup,
//! can answer another stock query. Expansion still belongs to lowering.
use super::*;
use chipwise_kinematics::lower::{Carried, OperationLowering};
use std::sync::atomic::{AtomicBool, Ordering};

struct Fresh;
impl OperationStore for Fresh {
    fn load(&self, _: usize, _: &Carried) -> Option<Arc<OperationLowering>> {
        None
    }

    fn save(&self, _: usize, _: &Carried, _: &Arc<OperationLowering>) {}
}

fn tool(shank: f64) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 6. }, 12.).unwrap(),
        AssemblyGeometry {
            stickout: 30.,
            shank_diameter: shank,
            neck: None,
            gauge_length: Some(50.),
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn binding(assembly: &Assembly) -> LowerTool<'_> {
    LowerTool {
        assembly,
        axis_lever_mm: None,
    }
}

#[test]
fn ordered_stock_approval_binds_every_operation_and_assembly() {
    let machine = bodiless("xyz");
    let setup = Setup::default();
    let stock = AnalyticStock::new(BLOCK, 0.01).unwrap();
    let original = tool(6.);
    let other = tool(8.);
    let mut paths = [
        crossings(Unit3::Z, [false; 2]),
        crossings(Unit3::Z, [true; 2]),
    ];
    paths[1].op = OpId("second".into());
    paths[1].tool = ToolId("other".into());
    let tools = BTreeMap::from([
        ("ball".into(), binding(&original)),
        ("other".into(), binding(&other)),
    ]);
    let control = LowerControl::default();
    let scene = ClearanceScene::new();
    let input = || LowerRequest {
        paths: &paths,
        machine: &machine,
        setup: &setup,
        scene: &scene,
        stock: &stock,
        tools: &tools,
        tolerance: ToleranceBudget::finishing(),
    };
    let key = |input: LowerRequest<'_, AnalyticStock>| {
        input.program_key([1; 16], &control, ClearancePolicy::AllTools)
    };
    let approved = key(input());
    assert!(approved.is_some());
    assert_ne!(
        approved,
        input().program_key([0; 16], &control, ClearancePolicy::AllTools)
    );
    assert_ne!(
        approved,
        key(LowerRequest {
            paths: &paths[..1],
            ..input()
        })
    );
    assert_ne!(
        approved,
        key(LowerRequest {
            paths: &[paths[1].clone(), paths[0].clone()],
            ..input()
        })
    );
    assert_ne!(
        approved,
        key(LowerRequest {
            tolerance: ToleranceBudget::roughing(),
            ..input()
        })
    );
    assert_ne!(
        approved,
        key(LowerRequest {
            setup: &Setup {
                start_joints: Some([0.; 6]),
                ..setup.clone()
            },
            ..input()
        })
    );
    let mut swapped = BTreeMap::from([
        ("ball".into(), binding(&other)),
        ("other".into(), binding(&original)),
    ]);
    assert_ne!(
        approved,
        key(LowerRequest {
            tools: &swapped,
            ..input()
        })
    );
    swapped.insert("ball".into(), binding(&original));
    assert_ne!(
        approved,
        key(LowerRequest {
            tools: &swapped,
            ..input()
        })
    );
    swapped.remove("other");
    assert_eq!(
        None,
        key(LowerRequest {
            tools: &swapped,
            ..input()
        })
    );

    let mut edit = paths.clone();
    edit[0]
        .tolerance
        .record(chipwise_geom::tolerance::ToleranceStage::Fitting, 1e-9)
        .unwrap();
    assert_ne!(
        approved,
        key(LowerRequest {
            paths: &edit,
            ..input()
        })
    );
    for change in 0..6 {
        let mut edit = paths.clone();
        let Span::ConstantAxis { moves, .. } = &mut edit[0].spans[0] else {
            unreachable!()
        };
        let first = &mut moves[0];
        match change {
            0 => first.kind = MoveKind::Link,
            1 => first.feed = Feed::Rapid,
            2 => first.tag.chip_clearance = true,
            3 => first.tag.wear = Some(chipwise_toolpath::CompensationChange::Left),
            4 => {
                let mut to = first.curve.end();
                to.z = to.z.next_up();
                first.curve = Curve3::line(first.curve.start(), to).unwrap();
            }
            _ => first.feed = Feed::PerMinute(f64::NAN),
        }
        let tested = key(LowerRequest {
            paths: &edit,
            ..input()
        });
        assert_ne!(approved, tested, "change {change}");
        assert_eq!(tested.is_none(), change == 5);
    }
}

#[test]
fn checked_approval_never_overrides_cancellation_or_a_changed_blank() {
    let machine = bodiless("xyz");
    let scene = ClearanceScene::new();
    let normal = AnalyticStock::new(BLOCK, 0.01).unwrap();
    let taller = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::new(-20., -10., -10.),
            max: Point3::new(20., 10., 18.),
        }),
        0.01,
    )
    .unwrap();
    let setup = Setup::default();
    let assembly = tool(6.);
    let tools = BTreeMap::from([("ball".into(), binding(&assembly))]);
    let paths = [crossings(Unit3::Z, [false; 2])];
    let input = || LowerRequest {
        paths: &paths,
        machine: &machine,
        setup: &setup,
        scene: &scene,
        stock: &normal,
        tools: &tools,
        tolerance: ToleranceBudget::finishing(),
    };
    let memo = ClearanceMemo::default();
    let identity = [1; 16];
    let control = LowerControl::default();
    let key = input()
        .program_key(identity, &control, ClearancePolicy::AllTools)
        .unwrap();
    let cancel = AtomicBool::new(false);
    let stop = |_, _, _| cancel.store(true, Ordering::Relaxed);
    let stop_in_lowering = LowerControl {
        cancel: Some(&cancel),
        progress: Some(&stop),
    };
    let interrupted = || {
        input().lower_cached(
            &stop_in_lowering,
            &Fresh,
            &memo,
            identity,
            ClearancePolicy::AllTools,
        )
    };
    assert!(matches!(
        interrupted(),
        Err(ChainError::Lowering(LoweringError::Canceled))
    ));
    assert!(!memo.approved(key, || false));
    cancel.store(false, Ordering::Relaxed);
    let lower = || {
        input()
            .lower_cached(&control, &Fresh, &memo, identity, ClearancePolicy::AllTools)
            .unwrap()
    };
    let cold = lower();
    assert!(memo.approved(key, || false));
    // On a memo hit, lowering must still call its own progress handler.
    assert!(matches!(
        interrupted(),
        Err(ChainError::Lowering(LoweringError::Canceled))
    ));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(matches!(
        interrupted(),
        Err(ChainError::Lowering(LoweringError::Canceled))
    ));
    let changed = || LowerRequest {
        stock: &taller,
        ..input()
    };
    let new_key = changed()
        .program_key(identity, &control, ClearancePolicy::AllTools)
        .unwrap();
    assert_ne!(key, new_key);
    let refusal = |memo| {
        changed()
            .lower_cached(&control, &Fresh, memo, identity, ClearancePolicy::AllTools)
            .unwrap_err()
    };
    let why = refusal(&memo);
    let direct = chipwise_camcore::link::certify_stock_before_expansion(
        &taller,
        [(&paths[0], &assembly)],
        input().tolerance,
        None,
    )
    .unwrap_err();
    assert!(matches!(
        direct.link_refusal,
        Some(pipeline::LinkRefusal::StockMotion {
            leg: Some((0, 1)),
            failure: pipeline::StockMotionFailure::Contact {
                component: chipwise_stockview::Component::Cutter,
                point,
            },
        }) if point.z > 14. && point.z < 18.
    ));
    assert!(matches!(&why, ChainError::Stock(detail) if **detail == direct));
    assert_eq!(
        why.to_string(),
        refusal(&ClearanceMemo::default()).to_string()
    );
    assert!(!memo.approved(new_key, || false));
    assert_eq!(lower().lowered, cold.lowered);
    for i in 0..ClearanceMemo::PROGRAMS {
        memo.remember(ProgramKey {
            geometry: [i as u8; 32],
            ..key
        });
    }
    assert!(!memo.approved(key, || false));
    assert_eq!(memo.programs.lock().unwrap().len(), ClearanceMemo::PROGRAMS);
    assert_eq!(lower().lowered, cold.lowered);
}

#[test]
fn indexed_approval_binds_the_incoming_prefix_and_never_approves_an_obstruction() {
    use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, ToolTable};

    let machine = bodiless("xyza-table");
    let scene = ClearanceScene::new();
    let normal = AnalyticStock::new(BLOCK, 0.01).unwrap();
    let setup = Setup::default();
    let assembly = tool(6.);
    let tools = BTreeMap::from([("ball".into(), binding(&assembly))]);
    let paths = [crossings(Unit3::Z, [false; 2])];
    let input = || LowerRequest {
        paths: &paths,
        machine: &machine,
        setup: &setup,
        scene: &scene,
        stock: &normal,
        tools: &tools,
        tolerance: ToleranceBudget::finishing(),
    };
    let control = LowerControl::default();
    let scene_id = [2; 16];
    let memo = ClearanceMemo::default();

    // An earlier operation entirely in air leaves every ray unchanged.
    // Its ordered continuous prefix is still a different input.
    let before = DexelStock::new(
        BLOCK,
        DexelSettings {
            spacing: Some(1.),
            ..Default::default()
        },
    )
    .unwrap();
    let mut table = ToolTable::new();
    table.insert(paths[0].tool.clone(), assembly.clone());
    let mut previous = paths[0].clone();
    previous.op = OpId("earlier".into());
    let after = before
        .commit(&previous, &table, CommitOptions::default())
        .unwrap();
    assert_eq!(before.material_fingerprint(), after.material_fingerprint());
    let prefix = |stock: &DexelStock| stock.continuous_stock().unwrap().fingerprint().unwrap();
    assert_ne!(prefix(&before), prefix(&after));
    let incoming = |stock: Arc<dyn StockSnapshot>| BTreeMap::from([(paths[0].op.0.clone(), stock)]);
    let first = incoming(Arc::new(before));
    let changed = incoming(Arc::new(after));
    let indexes = BTreeMap::from([(paths[0].op.0.clone(), [0.; 6])]);
    let policy = ClearancePolicy::Indexed {
        indexes: &indexes,
        incoming: &first,
    };
    let next = ClearancePolicy::Indexed {
        indexes: &indexes,
        incoming: &changed,
    };
    let key = input().program_key(scene_id, &control, policy).unwrap();
    let second = input().program_key(scene_id, &control, next).unwrap();
    assert_ne!(key, second);
    let different = BTreeMap::from([(paths[0].op.0.clone(), [0., 0., 0., 90., 0., 0.])]);
    for other in [
        ClearancePolicy::AllTools,
        ClearancePolicy::Indexed {
            indexes: &different,
            incoming: &first,
        },
        ClearancePolicy::Indexed {
            indexes: &indexes,
            incoming: &BTreeMap::new(),
        },
    ] {
        assert_ne!(key, input().program_key(scene_id, &control, other).unwrap());
    }
    let alternative = incoming(Arc::new(AnalyticStock::new(BLOCK, 0.01).unwrap()));
    assert!(
        input()
            .program_key(
                scene_id,
                &control,
                ClearancePolicy::Indexed {
                    indexes: &indexes,
                    incoming: &alternative,
                }
            )
            .is_none()
    );

    let run = |policy, memo: &ClearanceMemo| {
        input()
            .lower_cached(&control, &Fresh, memo, scene_id, policy)
            .unwrap()
            .lowered
    };
    let hits = || memo.program_hits.load(Ordering::Relaxed);
    let cold = run(policy, &memo);
    assert_eq!(hits(), 0);
    assert_eq!(run(policy, &memo), cold);
    assert_eq!(hits(), 1);
    assert_eq!(run(next, &memo), run(next, &ClearanceMemo::default()));
    assert_eq!(hits(), 1);
    assert_eq!(run(next, &memo), cold);
    assert_eq!(hits(), 2);

    let mut displaced = setup.clone();
    displaced.work_from_part[3] = 1.;
    let other = tool(8.);
    let swapped = BTreeMap::from([("ball".into(), binding(&other))]);
    for (mount, table) in [(&displaced, &tools), (&setup, &swapped)] {
        let edited = || LowerRequest {
            setup: mount,
            tools: table,
            ..input()
        };
        let edited_key = edited().program_key(scene_id, &control, policy).unwrap();
        assert_ne!(edited_key, key);
        let solve = |memo| {
            edited()
                .lower_cached(&control, &Fresh, memo, scene_id, policy)
                .unwrap()
                .lowered
        };
        assert_eq!(solve(&memo), solve(&ClearanceMemo::default()));
        assert_eq!(hits(), 2);
    }

    // Same command stream. The low crossing at Z14 now enters material.
    let taller = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::new(-20., -10., -10.),
            max: Point3::new(20., 10., 18.),
        }),
        0.01,
    )
    .unwrap();
    let blocked = || LowerRequest {
        stock: &taller,
        ..input()
    };
    let refuse = |memo| {
        blocked()
            .lower_cached(&control, &Fresh, memo, scene_id, next)
            .unwrap_err()
    };
    let failure = refuse(&memo);
    assert!(matches!(failure, ChainError::Stock(_)));
    assert_eq!(
        failure.to_string(),
        refuse(&ClearanceMemo::default()).to_string()
    );
    assert_eq!(hits(), 2);
    let rejected = blocked().program_key(scene_id, &control, next).unwrap();
    assert!(!memo.approved(rejected, || false));
    assert_eq!(run(policy, &memo), cold);
    assert_eq!(hits(), 3);
}

#[test]
fn indexed_feed_edit_reuses_geometry_but_checks_clocks_and_actual_commands() {
    let machine = bodiless("xyza-table");
    let scene = ClearanceScene::new();
    let setup = Setup::default();
    let stock = AnalyticStock::new(BLOCK, 0.01).unwrap();
    let assembly = tool(6.);
    let tools = BTreeMap::from([("ball".into(), binding(&assembly))]);
    let original = crossings(Unit3::Z, [false; 2]);
    let indexes = BTreeMap::from([(original.op.0.clone(), [0.; 6])]);
    let policy = ClearancePolicy::Indexed {
        indexes: &indexes,
        incoming: &BTreeMap::new(),
    };
    let control = LowerControl::default();
    let memo = ClearanceMemo::default();
    let hits = || memo.program_hits.load(Ordering::Relaxed);
    let request = |path| LowerRequest {
        paths: std::slice::from_ref(path),
        machine: &machine,
        setup: &setup,
        scene: &scene,
        stock: &stock,
        tools: &tools,
        tolerance: ToleranceBudget::finishing(),
    };
    let key = |path| {
        request(path)
            .program_key([3; 16], &control, policy)
            .unwrap()
    };
    let run = |path, cache: &ClearanceMemo| {
        request(path)
            .lower_cached(&control, &Fresh, cache, [3; 16], policy)
            .map(|out| out.lowered)
    };
    let change = |feed, height| {
        let mut path = original.clone();
        let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
            unreachable!()
        };
        moves[0].feed = feed;
        for m in &mut moves[..3] {
            let Curve3::Line { from, to } = &mut m.curve else {
                unreachable!()
            };
            for tip in [from, to] {
                if tip.z == 14. {
                    tip.z = height;
                }
            }
        }
        path
    };
    let first = run(&original, &memo).unwrap();
    let faster = change(Feed::PerMinute(660.), 14.);
    assert_eq!(key(&original).geometry, key(&faster).geometry);
    assert_ne!(key(&original).rates, key(&faster).rates);
    let warm = run(&faster, &memo).unwrap();
    assert_eq!(hits(), 1);
    assert_eq!(warm, run(&faster, &ClearanceMemo::default()).unwrap());
    assert!(
        warm.moves()
            .any(|m| m.semantic == MoveKind::Plunge && m.feed == Feed::PerMinute(660.))
    );
    assert!(warm.total_time_s < first.total_time_s);

    // A valid positive rate can overflow the stock timeline. A prior
    // approval must not convert this into a machine-only refusal.
    let overflow = change(Feed::PerMinute(f64::MIN_POSITIVE), 14.);
    assert_eq!(key(&original).geometry, key(&overflow).geometry);
    let refuse = |path| {
        let failure = run(path, &memo).unwrap_err();
        assert!(matches!(failure, ChainError::Stock(_)));
        assert_eq!(
            failure.to_string(),
            run(path, &ClearanceMemo::default())
                .unwrap_err()
                .to_string()
        );
        assert_eq!(hits(), 1);
        failure.to_string()
    };
    assert!(refuse(&overflow).contains("duration is not representable"));

    // A changed but clear trajectory at the original rate must miss.
    // Lowering it into material must still refuse the rapid.
    let raised = change(Feed::PerMinute(300.), 15.);
    assert_eq!(key(&original).rates, key(&raised).rates);
    assert_ne!(key(&original).geometry, key(&raised).geometry);
    assert_eq!(
        run(&raised, &memo).unwrap(),
        run(&raised, &ClearanceMemo::default()).unwrap()
    );
    assert_eq!(hits(), 1);
    let blocked = change(Feed::PerMinute(300.), 8.);
    refuse(&blocked);
    assert_eq!(run(&original, &memo).unwrap(), first);
    assert_eq!(hits(), 2);
    assert_eq!(memo.programs.lock().unwrap().len(), 2);
}

#[test]
fn stock_identity_keeps_arrivals_feed_modes_and_machine_events() {
    use chipwise_toolpath::{Contact, InterpRule, MachineEvent, PoseSample};
    let sample = |x| PoseSample {
        tip: Point3::new(x, 0., 15.),
        axis: Unit3::Z,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(300.),
        contact: None,
        tag: MoveTag::default(),
    };
    let identity = |samples, seconds| {
        let mut path = crossings(Unit3::Z, [false; 2]);
        path.spans = vec![
            Span::Simultaneous {
                samples,
                rule: InterpRule::TipLinearAxisSlerp,
            },
            Span::Event(MachineEvent::Dwell { seconds }),
        ];
        chipwise_camcore::link::stock_command_key(&path).unwrap()
    };
    let original = vec![sample(1.), sample(2.), sample(3.)];
    let key = identity(original.clone(), 1.);
    assert_ne!(key.geometry, identity(original.clone(), 2.).geometry);
    for index in 0..original.len() {
        let mut faster = original.clone();
        faster[index].feed = Feed::PerMinute(330.);
        let changed = identity(faster, 1.);
        assert_eq!(key.geometry, changed.geometry);
        assert_ne!(key.rates, changed.rates);
        for edit in 0..9 {
            let mut samples = original.clone();
            let target = &mut samples[index];
            match edit {
                0 => target.tag.rapid_clearance_certified = true,
                1 => target.feed = Feed::PerRevolution(300.),
                2 => target.kind = MoveKind::Link,
                3 => target.axis = Unit3::Y,
                4 => target.tip.y = -0.,
                5 => {
                    target.contact = Some(Contact {
                        point: target.tip,
                        normal: Unit3::Z,
                    })
                }
                6 => target.tag.source = vec![1, 3],
                7 => target.tag.pass = Some(0),
                _ => target.tag.compensation = chipwise_toolpath::CompensationSide::Left,
            }
            assert_ne!(
                key.geometry,
                identity(samples, 1.).geometry,
                "sample {index}, edit {edit}"
            );
        }
    }
}

#[test]
fn stock_validation_reports_the_affected_slot_and_the_original_error() {
    let machine = bodiless("xyz");
    let setup = Setup::default();
    let stock = AnalyticStock::new(BLOCK, 0.01).unwrap();
    let scene = ClearanceScene::new();
    let assembly = tool(6.);
    let tools = BTreeMap::from([("ball".into(), binding(&assembly))]);
    let good = crossings(Unit3::Z, [false; 2]);
    let mut broken = good.clone();
    let Span::ConstantAxis { moves, .. } = &mut broken.spans[0] else {
        unreachable!()
    };
    moves[2].feed = Feed::PerMinute(0.);
    let expected = broken
        .validate(&ValidateOptions::default())
        .unwrap_err()
        .remove(0);
    assert_eq!(expected.item, Some(2));
    assert!(expected.location.is_some());
    // Operation labels alone do not identify the failing table slot.
    for (op, paths) in [(1, [&good, &broken]), (0, [&broken, &good])] {
        let paths = paths.map(Clone::clone);
        let failure = LowerRequest {
            paths: &paths,
            machine: &machine,
            setup: &setup,
            scene: &scene,
            stock: &stock,
            tools: &tools,
            tolerance: ToleranceBudget::finishing(),
        }
        .lower_cached(
            &LowerControl::default(),
            &Fresh,
            &ClearanceMemo::default(),
            [1; 16],
            ClearancePolicy::AllTools,
        )
        .unwrap_err();
        let finding = failure.finding();
        assert_eq!(finding.code.as_str(), "lower.invalid_toolpath");
        assert_eq!(
            finding.source.unwrap(),
            chipwise_finding::Span { span: 0, index: 2 }
        );
        assert_eq!(
            finding.at.unwrap().xyz,
            expected.location.unwrap().to_array()
        );
        assert!(
            matches!(
                failure,
                ChainError::Lowering(LoweringError::InvalidToolpath { op: slot, ref error })
                    if slot == op && **error == expected
            ),
            "{failure:?}"
        );
    }
}
